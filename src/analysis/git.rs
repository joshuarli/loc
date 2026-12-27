//! Counting the files git tracks, in the working tree (`--git`) or in a revision (`loc diff`).

use std::{
	borrow::Cow,
	collections::HashMap,
	io::{BufRead as _, BufReader, ErrorKind, Read as _, Write as _},
	path::{Component, Path, PathBuf},
	process::{Child, ChildStdin, ChildStdout, Command, Stdio},
	sync::atomic::{AtomicUsize, Ordering},
	thread,
};

use anyhow::{Context as _, Result, ensure};
use ignore::overrides::{Override, OverrideBuilder};

use super::{
	attributes::{Attributes, DirCache},
	pipeline::{self, FileFilter},
	stats::{AnalysisResults, FileCounts},
};
use crate::{config::AnalysisConfig, langs::Language};

/// The `--exclude` patterns a walk applies as overrides.
pub(super) fn exclusions(root: &Path, config: &AnalysisConfig) -> Result<Option<Override>> {
	if config.exclude_patterns.is_empty() {
		return Ok(None);
	}
	let mut builder = OverrideBuilder::new(root);
	for pattern in &config.exclude_patterns {
		// OverrideBuilder treats patterns without '!' as include rules, so we invert to enforce exclusion.
		let glob: Cow<'_, str> =
			if pattern.starts_with('!') { Cow::Borrowed(pattern.as_str()) } else { Cow::Owned(format!("!{pattern}")) };
		builder.add(&glob)?;
	}
	Ok(Some(builder.build()?))
}

fn git(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
	let output = Command::new("git").arg("-C").arg(dir).args(args).output().context("git isn't installed")?;
	ensure!(
		output.status.success(),
		"{}",
		String::from_utf8_lossy(&output.stderr).trim().trim_start_matches("fatal: ")
	);
	Ok(output.stdout)
}

/// The directory to run git in for an analysis root, and the pathspec that selects the root within it.
fn locate(root: &Path) -> (PathBuf, PathBuf) {
	if root.is_file() {
		let dir = root.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
		(dir.to_path_buf(), root.file_name().map_or_else(PathBuf::new, PathBuf::from))
	} else {
		(root.to_path_buf(), PathBuf::from("."))
	}
}

/// A path as git prints it with `-z`: raw bytes on Unix, UTF-8 elsewhere.
#[cfg(unix)]
pub(super) fn path_from_git(bytes: &[u8]) -> PathBuf {
	use std::os::unix::ffi::OsStrExt as _;
	PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

#[cfg(not(unix))]
pub(super) fn path_from_git(bytes: &[u8]) -> PathBuf {
	PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

/// Which version of the tracked files to count.
pub enum Snapshot<'a> {
	/// The current contents of the tracked files on disk, and optionally of those tracked in submodules.
	WorkingTree { submodules: bool },
	/// The files as they are in a commit, tag or other revision.
	Revision(&'a str),
}

/// A tracked file: its path relative to the directory git ran in, and its object id.
struct Entry<'a> {
	path: PathBuf,
	object: &'a [u8],
}

/// Count the files git tracks under `root` in `snapshot`, with the walk's filters: exclusions, hidden files, depth and languages.
///
/// `.gitignore` doesn't apply, since a tracked file is part of the repository whatever its patterns say. Symlinks aren't counted, nor are submodules unless asked for, since a revision's submodule contents aren't in this repository.
///
/// # Errors
///
/// Returns an error if git isn't installed, `root` isn't in a repository, or the revision doesn't exist.
///
/// # Panics
///
/// Panics if a counting thread panics.
pub fn count_snapshot(
	root: &Path,
	snapshot: &Snapshot,
	config: &AnalysisConfig,
	collect_details: bool,
) -> Result<AnalysisResults> {
	count_snapshot_counted(root, snapshot, config, collect_details, None)
}

pub(super) fn count_snapshot_counted(
	root: &Path,
	snapshot: &Snapshot,
	config: &AnalysisConfig,
	collect_details: bool,
	selected: Option<&pipeline::CountedPaths>,
) -> Result<AnalysisResults> {
	let (dir, pathspec) = locate(root);
	let pathspec = pathspec.to_string_lossy();
	let listing = match snapshot {
		Snapshot::WorkingTree { submodules } => {
			let recurse = if *submodules { "--recurse-submodules" } else { "--no-recurse-submodules" };
			git(&dir, &["ls-files", "-s", "-z", recurse, "--", &pathspec])?
		}
		Snapshot::Revision(revision) => git(&dir, &["ls-tree", "-r", "-z", revision, "--", &pathspec])?,
	};
	let filter = PathFilter::new(&dir, config, root.is_file())?;
	// The working tree's attributes apply to every snapshot, so `loc diff` judges both sides alike. Paths are given joined to `dir`.
	let attributes = config.respect_gitattributes.then(|| Attributes::on_disk(&dir));
	let languages = file_filter(config, attributes.as_ref(), selected);
	let records: Vec<&[u8]> = listing.split(|&b| b == 0).filter(|record| !record.is_empty()).collect();
	// Workers take batches from a shared counter, so they stay evenly loaded, and each batch is a run of nearby paths.
	let next = AtomicUsize::new(0);
	let threads = thread::available_parallelism().map_or(4, usize::from).min(records.len().div_ceil(BATCH)).max(1);
	let partials = thread::scope(|scope| {
		let workers: Vec<_> = (0..threads)
			.map(|_| {
				scope.spawn(|| -> Result<AnalysisResults> {
					let mut counter = Counter::new(snapshot, &dir, root, languages, collect_details)?;
					let mut excluded_dirs = HashMap::new();
					let mut cache = DirCache::default();
					let mut batch = Vec::with_capacity(BATCH);
					loop {
						let start = next.fetch_add(BATCH, Ordering::Relaxed);
						if start >= records.len() {
							break;
						}
						batch.clear();
						for i in start..records.len().min(start + BATCH) {
							let (mode, object, path) = parse_record(records[i], snapshot)?;
							// A conflicted file is listed once per stage.
							let repeated =
								i > 0 && parse_record(records[i - 1], snapshot).is_ok_and(|(_, _, last)| last == path);
							if !is_regular(mode) || repeated {
								continue;
							}
							let path = path_from_git(path);
							if filter.allows(&path, &mut excluded_dirs)
								&& pipeline::could_count(&dir.join(&path), languages, &mut cache)
							{
								batch.push(Entry { path, object });
							}
						}
						counter.count(&batch, &mut cache)?;
					}
					counter.finish()
				})
			})
			.collect();
		workers.into_iter().map(|worker| worker.join().expect("counting thread panicked")).collect::<Result<Vec<_>>>()
	})?;
	Ok(partials.into_iter().fold(AnalysisResults::with_language_capacity(), |mut all, part| {
		all.merge(part);
		all
	}))
}

/// A file some of the counted revisions have: its object and path, and which of their sets of attributes judges it.
struct Tracked {
	record: Box<[u8]>,
	attributes: usize,
}

/// A counted file: its language, lines and size.
type Counted = (&'static Language, FileCounts, u64);

/// Count the files of the repository holding `dir` as they are in each of `revisions`, with the walk's filters.
///
/// Every revision is judged by the `.gitattributes` files in its own tree and read only from git objects, so its counts don't depend on the checkout or on the other revisions. A file that several revisions share is counted once.
///
/// # Errors
///
/// Returns an error if git isn't installed, `dir` isn't in a repository, or a revision or one of its files can't be read.
///
/// # Panics
///
/// Panics if a counting thread panics.
pub fn count_revisions(dir: &Path, revisions: &[String], config: &AnalysisConfig) -> Result<Vec<AnalysisResults>> {
	let filter = PathFilter::new(dir, config, false)?;
	let mut excluded_dirs = HashMap::new();
	// Revisions whose `.gitattributes` files are the same share one set of rules, and the files judged by them.
	let mut sets: HashMap<Vec<Box<[u8]>>, usize> = HashMap::new();
	let mut attributes: Vec<Option<Attributes>> = Vec::new();
	let mut known: Vec<HashMap<Box<[u8]>, Option<usize>>> = Vec::new();
	let mut files: Vec<Tracked> = Vec::new();
	let mut trees: Vec<Vec<usize>> = Vec::with_capacity(revisions.len());
	for revision in revisions {
		let read = || format!("couldn't read revision `{revision}`");
		let listing = git(dir, &["ls-tree", "-r", "-z", "--full-tree", "--end-of-options", revision]).with_context(read)?;
		let records: Vec<&[u8]> = listing.split(|&b| b == 0).filter(|record| !record.is_empty()).collect();
		let mut rules: Vec<Box<[u8]>> = Vec::new();
		if config.respect_gitattributes {
			for record in &records {
				let (mode, _, path) = parse_tree_record(record)?;
				if is_regular(mode) && (path == b".gitattributes" || path.ends_with(b"/.gitattributes")) {
					rules.push((*record).into());
				}
			}
		}
		let set = if let Some(&set) = sets.get(&rules) {
			set
		} else {
			attributes.push(if rules.is_empty() { None } else { Some(tree_attributes(dir, &rules).with_context(read)?) });
			known.push(HashMap::new());
			sets.insert(rules, attributes.len() - 1);
			attributes.len() - 1
		};
		let languages = file_filter(config, attributes[set].as_ref(), None);
		let mut cache = DirCache::default();
		let mut tree = Vec::with_capacity(records.len());
		for record in records {
			let index = if let Some(&index) = known[set].get(record) {
				index
			} else {
				let (mode, _, path) = parse_tree_record(record)?;
				let path = path_from_git(path);
				let counts = is_regular(mode)
					&& filter.allows(&path, &mut excluded_dirs)
					&& pipeline::could_count(&path, languages, &mut cache);
				let index = counts.then(|| {
					files.push(Tracked { record: record.into(), attributes: set });
					files.len() - 1
				});
				known[set].insert(record.into(), index);
				index
			};
			tree.extend(index);
		}
		trees.push(tree);
	}
	let counted = count_tracked(dir, &files, &attributes, config)?;
	Ok(trees
		.into_iter()
		.map(|tree| {
			let mut results = AnalysisResults::with_language_capacity();
			for (language, counts, size) in tree.into_iter().filter_map(|index| counted[index].as_ref()) {
				results.add_file(language, counts.clone(), *size, None);
			}
			results
		})
		.collect())
}

/// The attributes set by the `.gitattributes` files that `rules`, records of a tree's listing, name.
fn tree_attributes(dir: &Path, rules: &[Box<[u8]>]) -> Result<Attributes> {
	let mut files = Vec::with_capacity(rules.len());
	for record in rules {
		let (_, object, path) = parse_tree_record(record)?;
		let contents = git(dir, &["cat-file", "blob", std::str::from_utf8(object).context("unexpected git output")?])?;
		files.push((path_from_git(path), contents));
	}
	Ok(Attributes::loaded(files))
}

/// Count each of `files`, in the same order. `None` is a file that doesn't count.
fn count_tracked(
	dir: &Path,
	files: &[Tracked],
	attributes: &[Option<Attributes>],
	config: &AnalysisConfig,
) -> Result<Vec<Option<Counted>>> {
	let next = AtomicUsize::new(0);
	let threads = thread::available_parallelism().map_or(4, usize::from).min(files.len().div_ceil(BATCH));
	let parts = thread::scope(|scope| {
		let workers: Vec<_> = (0..threads)
			.map(|_| {
				scope.spawn(|| -> Result<Vec<(usize, Vec<Option<Counted>>)>> {
					let mut objects = Objects::open(dir)?;
					let mut counted = Vec::new();
					loop {
						let start = next.fetch_add(BATCH, Ordering::Relaxed);
						if start >= files.len() {
							break;
						}
						let batch = files[start..files.len().min(start + BATCH)]
							.iter()
							.map(|file| {
								let (_, object, path) = parse_tree_record(&file.record)?;
								Ok((file.attributes, Entry { path: path_from_git(path), object }))
							})
							.collect::<Result<Vec<_>>>()?;
						objects.request(batch.iter().map(|(_, entry)| entry.object))?;
						// A cache remembers one set's rules, so each set in the batch starts afresh.
						let mut cache = (usize::MAX, DirCache::default());
						let mut results = Vec::with_capacity(batch.len());
						for (set, entry) in &batch {
							if cache.0 != *set {
								cache = (*set, DirCache::default());
							}
							let (contents, size) = objects.next(&entry.path)?;
							let languages = file_filter(config, attributes[*set].as_ref(), None);
							results.push(
								pipeline::count_bytes(&entry.path, contents, languages, &mut cache.1)
									.map(|(language, counts)| (language, counts, size)),
							);
						}
						counted.push((start, results));
					}
					objects.close()?;
					Ok(counted)
				})
			})
			.collect();
		workers.into_iter().map(|worker| worker.join().expect("counting thread panicked")).collect::<Result<Vec<_>>>()
	})?;
	let mut parts: Vec<_> = parts.into_iter().flatten().collect();
	parts.sort_unstable_by_key(|&(start, _)| start);
	Ok(parts.into_iter().flat_map(|(_, results)| results).collect())
}

const fn file_filter<'a>(
	config: &'a AnalysisConfig,
	attributes: Option<&'a Attributes>,
	counted: Option<&'a pipeline::CountedPaths>,
) -> FileFilter<'a> {
	FileFilter {
		include: config.include_languages.as_slice(),
		exclude: config.exclude_languages.as_slice(),
		include_generated: config.include_generated,
		attributes,
		extensions: config.include_extensions.as_slice(),
		counted,
	}
}

/// Whether a listed mode is a regular file's: not a symlink's (120000) or a submodule's (160000).
fn is_regular(mode: &[u8]) -> bool {
	matches!(mode, b"100644" | b"100755")
}

/// How many listed files a worker takes at a time.
const BATCH: usize = 256;

/// A record's mode, object id and path. `ls-files -s` prints "<mode> <object> <stage>\t<path>", `ls-tree` "<mode> <type> <object>\t<path>".
fn parse_record<'a>(record: &'a [u8], snapshot: &Snapshot) -> Result<(&'a [u8], &'a [u8], &'a [u8])> {
	match snapshot {
		Snapshot::Revision(_) => parse_tree_record(record),
		Snapshot::WorkingTree { .. } => parse_listed(record, 1),
	}
}

/// An `ls-tree` record's mode, object id and path.
fn parse_tree_record(record: &[u8]) -> Result<(&[u8], &[u8], &[u8])> {
	parse_listed(record, 2)
}

/// A record's mode, the object id that is its field number `object`, counted from zero, and path.
fn parse_listed(record: &[u8], object: usize) -> Result<(&[u8], &[u8], &[u8])> {
	let tab = memchr::memchr(b'\t', record).context("unexpected git output")?;
	let mut fields = record[..tab].split(|&b| b == b' ');
	let mode = fields.next().context("unexpected git output")?;
	let object = fields.nth(object - 1).context("unexpected git output")?;
	Ok((mode, object, &record[tab + 1..]))
}

/// Git objects read through a `git cat-file --batch` of the caller's own, since git decompresses them one at a time.
struct Objects {
	git: Child,
	requests: ChildStdin,
	output: BufReader<ChildStdout>,
	contents: Vec<u8>,
}

impl Objects {
	fn open(dir: &Path) -> Result<Self> {
		let mut git = Command::new("git")
			.arg("-C")
			.arg(dir)
			.args(["cat-file", "--batch"])
			.stdin(Stdio::piped())
			.stdout(Stdio::piped())
			.spawn()
			.context("git isn't installed")?;
		let requests = git.stdin.take().context("no stdin for git")?;
		let output = BufReader::with_capacity(256 * 1024, git.stdout.take().context("no stdout for git")?);
		Ok(Self { git, requests, output, contents: Vec::new() })
	}

	/// Ask for up to a batch of objects, to be read with [`Objects::next`] in the same order. Their ids (256 of them) fit in the pipe, so git can't block us by not reading them yet.
	fn request<'a>(&mut self, objects: impl Iterator<Item = &'a [u8]>) -> Result<()> {
		let mut ids = Vec::with_capacity(BATCH * 41);
		for object in objects {
			ids.extend_from_slice(object);
			ids.push(b'\n');
		}
		self.requests.write_all(&ids)?;
		self.requests.flush()?;
		Ok(())
	}

	/// The contents and size of the next object asked for, which is the file at `path`.
	fn next(&mut self, path: &Path) -> Result<(&[u8], u64)> {
		let mut header = Vec::new();
		self.output.read_until(b'\n', &mut header)?;
		// "<object> blob <size>\n", then the contents and a newline.
		let size = std::str::from_utf8(&header)
			.ok()
			.and_then(|header| header.trim_end().rsplit(' ').next()?.parse::<u64>().ok())
			.with_context(|| {
				format!("git couldn't read {}: {}", path.display(), String::from_utf8_lossy(&header).trim())
			})?;
		self.contents.clear();
		self.output.by_ref().take(size + 1).read_to_end(&mut self.contents)?;
		self.contents.pop();
		Ok((&self.contents, size))
	}

	fn close(self) -> Result<()> {
		let Self { mut git, requests, .. } = self;
		drop(requests);
		ensure!(git.wait()?.success(), "git cat-file failed");
		Ok(())
	}
}

/// A worker's way of counting the files it's given: from disk, or from git objects.
enum Counter<'a> {
	Files {
		dir: &'a Path,
		root: &'a Path,
		languages: FileFilter<'a>,
		collect_details: bool,
		results: AnalysisResults,
		skipped: u64,
	},
	Objects {
		dir: &'a Path,
		languages: FileFilter<'a>,
		collect_details: bool,
		results: AnalysisResults,
		objects: Objects,
	},
}

impl<'a> Counter<'a> {
	fn new(
		snapshot: &Snapshot,
		dir: &'a Path,
		root: &'a Path,
		languages: FileFilter<'a>,
		collect_details: bool,
	) -> Result<Self> {
		let results = AnalysisResults::default();
		if matches!(snapshot, Snapshot::WorkingTree { .. }) {
			return Ok(Self::Files { dir, root, languages, collect_details, results, skipped: 0 });
		}
		Ok(Self::Objects { dir, languages, collect_details, results, objects: Objects::open(dir)? })
	}

	fn count(&mut self, batch: &[Entry], cache: &mut DirCache) -> Result<()> {
		match self {
			Self::Files { dir, root, languages, collect_details, results, skipped } => {
				for entry in batch {
					// A tracked file deleted from disk isn't there to count; other failures count as skipped.
					if let Err(err) = pipeline::process_file(
						&dir.join(&entry.path),
						root,
						results,
						*collect_details,
						*languages,
						cache,
					) && !err.chain().any(|cause| {
						cause.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == ErrorKind::NotFound)
					}) {
						*skipped += 1;
					}
				}
			}
			Self::Objects { dir, languages, collect_details, results, objects } => {
				objects.request(batch.iter().map(|entry| entry.object))?;
				for entry in batch {
					let (contents, size) = objects.next(&entry.path)?;
					if let Some((language, counts)) =
						pipeline::count_bytes(&dir.join(&entry.path), contents, *languages, cache)
					{
						results.add_file(
							language,
							counts,
							size,
							collect_details.then(|| entry.path.display().to_string()),
						);
					}
				}
			}
		}
		Ok(())
	}

	fn finish(self) -> Result<AnalysisResults> {
		match self {
			Self::Files { mut results, skipped, .. } => {
				results.set_skipped_entries(skipped);
				Ok(results)
			}
			Self::Objects { results, objects, .. } => {
				objects.close()?;
				Ok(results)
			}
		}
	}
}

/// The filters a walk of the root applies, for a list of paths relative to it.
pub(super) struct PathFilter {
	exclusions: Option<Override>,
	include_hidden: bool,
	max_depth: Option<usize>,
	/// A single file named as the root is counted whatever its name, as a walk would.
	single_file: bool,
}

impl PathFilter {
	pub(super) fn new(dir: &Path, config: &AnalysisConfig, single_file: bool) -> Result<Self> {
		Ok(Self {
			exclusions: exclusions(dir, config)?,
			include_hidden: config.include_hidden,
			max_depth: config.max_depth,
			single_file,
		})
	}

	/// `excluded_dirs` remembers which directories are excluded, since nearby files share them.
	pub(super) fn allows(&self, path: &Path, excluded_dirs: &mut HashMap<PathBuf, bool>) -> bool {
		if self.single_file {
			return true;
		}
		let components: Vec<_> = path.components().collect();
		if self.max_depth.is_some_and(|depth| components.len() > depth) {
			return false;
		}
		if !self.include_hidden
			&& components
				.iter()
				.any(|c| matches!(c, Component::Normal(name) if name.as_encoded_bytes().starts_with(b".")))
		{
			return false;
		}
		// A walk doesn't enter an excluded directory, so a path is out if any directory above it is.
		let Some(exclusions) = &self.exclusions else { return true };
		let Some((name, dirs)) = components.split_last() else { return true };
		let mut prefix = PathBuf::new();
		for component in dirs {
			prefix.push(component);
			if let Some(&excluded) = excluded_dirs.get(&prefix) {
				if excluded {
					return false;
				}
				continue;
			}
			let excluded = exclusions.matched(&prefix, true).is_ignore();
			excluded_dirs.insert(prefix.clone(), excluded);
			if excluded {
				return false;
			}
		}
		prefix.push(name);
		!exclusions.matched(&prefix, false).is_ignore()
	}
}
