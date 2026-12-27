use std::{
	fs,
	io::Write,
	path::{Path, PathBuf},
	process::{Command, Stdio},
	time::{Duration, Instant},
};

fn loc() -> Command {
	Command::new(env!("CARGO_BIN_EXE_loc"))
}

fn fixtures() -> PathBuf {
	Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures")
}

/// A fresh, empty directory for one test under cargo's temporary directory.
fn scratch_dir(name: &str) -> PathBuf {
	let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
	let _ = fs::remove_dir_all(&dir);
	fs::create_dir_all(&dir).unwrap();
	dir
}

#[test]
fn closed_stdout_exits_quietly() {
	let mut child =
		loc().arg(fixtures()).args(["-v", "-o", "json"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
	// Close the reading end before loc writes anything, as `loc | head -0` would.
	drop(child.stdout.take());
	let output = child.wait_with_output().unwrap();
	assert!(output.status.success(), "exit status {:?}", output.status);
	assert!(output.stderr.is_empty(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
}

#[test]
fn help_exits_quietly_with_no_pipe_reader() {
	let (reader, writer) = std::io::pipe().unwrap();
	drop(reader);
	let output = loc().arg("--help").stdout(writer).output().unwrap();
	assert!(output.status.success(), "exit status {:?}", output.status);
	assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
}

#[test]
fn root_options_with_values_preserve_subcommand_dispatch() {
	let run_help = |options: &[&str]| {
		let mut child = loc()
			.args(options)
			.args(["langs", "--help"])
			.stdin(Stdio::null())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped())
			.spawn()
			.unwrap();
		let deadline = Instant::now() + Duration::from_secs(10);
		while child.try_wait().unwrap().is_none() {
			if Instant::now() >= deadline {
				let _ = child.kill();
				child.wait().unwrap();
				panic!("subcommand dispatch stalled for {options:?}");
			}
			std::thread::sleep(Duration::from_millis(10));
		}
		child.wait_with_output().unwrap()
	};
	let expected = run_help(&[]);
	assert!(expected.status.success());
	assert!(expected.stdout.starts_with(b"List all supported programming languages\n"));
	let options: &[&[&str]] = &[
		&["--verbose"],
		&["--output=json"],
		&["--output", "json"],
		&["-ojson"],
		&["-o", "json"],
		&["-vojson"],
		&["-vo", "json"],
	];
	for options in options {
		let output = run_help(options);
		assert!(output.status.success(), "{options:?}: {}", String::from_utf8_lossy(&output.stderr));
		assert_eq!(output.stdout, expected.stdout, "{options:?}");
		assert!(output.stderr.is_empty(), "{options:?}");
	}
}

#[test]
fn stdin_operand_prevents_later_subcommand_dispatch() {
	let output = loc().args(["--no-config", "-", "langs"]).stdin(Stdio::null()).output().unwrap();
	assert_eq!(output.status.code(), Some(1));
	assert!(output.stdout.is_empty());
	assert_eq!(
		String::from_utf8(output.stderr).unwrap(),
		"Error: `-` reads the paths to count from standard input, so it can't be given with other paths\n"
	);
}

#[test]
fn by_dir_sorts_directories_by_file_count() {
	let root = scratch_dir("by_dir_sorts_directories_by_file_count");
	// `long` has the most lines, `many` the most files.
	fs::create_dir(root.join("long")).unwrap();
	fs::write(root.join("long").join("main.rs"), "fn main() {}\n".repeat(100)).unwrap();
	fs::create_dir(root.join("many")).unwrap();
	for name in ["a.rs", "b.rs", "c.rs"] {
		fs::write(root.join("many").join(name), "fn f() {}\n").unwrap();
	}
	let output = loc().arg(&root).args(["-D", "-s", "files", "-o", "json"]).output().unwrap();
	assert!(output.status.success());
	let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
	let dirs: Vec<&str> = report["directories"].as_array().unwrap().iter().map(|dir| dir["name"].as_str().unwrap()).collect();
	assert_eq!(dirs, ["many", "long"]);
}

#[test]
fn invalid_value_names_the_option_and_suggests_one() {
	let output = loc().args(["-o", "xml"]).output().unwrap();
	assert!(!output.status.success());
	let stderr = String::from_utf8(output.stderr).unwrap();
	assert!(stderr.contains("'--output <OUTPUT>'"), "{stderr}");
	assert!(stderr.contains("possible values: human, json, json-compact"), "{stderr}");
}

#[test]
fn git_counts_only_tracked_files() {
	let root = scratch_dir("git_counts_only_tracked_files");
	let git =
		|args: &[&str]| assert!(Command::new("git").arg("-C").arg(&root).args(args).output().unwrap().status.success());
	git(&["init", "-q"]);
	fs::create_dir(root.join("src")).unwrap();
	fs::write(root.join("src").join("tracked.rs"), "fn main() {}\n").unwrap();
	fs::write(root.join("top.py"), "x = 1\n").unwrap();
	git(&["add", "src/tracked.rs", "top.py"]);
	fs::write(root.join("src").join("untracked.rs"), "fn f() {}\n").unwrap();
	let files = |args: &[&str]| {
		let output = loc().args(args).args(["-v", "-o", "json"]).output().unwrap();
		assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
		let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
		let mut paths: Vec<String> = report["languages"]
			.as_array()
			.unwrap()
			.iter()
			.flat_map(|lang| {
				lang["files"].as_array().unwrap().iter().map(|file| file["path"].as_str().unwrap().replace('\\', "/"))
			})
			.collect();
		paths.sort();
		paths
	};
	let root_arg = root.to_str().unwrap();
	assert_eq!(files(&[root_arg]), ["src/tracked.rs", "src/untracked.rs", "top.py"]);
	assert_eq!(files(&[root_arg, "--git"]), ["src/tracked.rs", "top.py"]);
	// What git tracks counts even if an ignore pattern matches it.
	fs::write(root.join(".gitignore"), "*.py\n").unwrap();
	assert_eq!(files(&[root_arg, "--git"]), ["src/tracked.rs", "top.py"]);
	// A subdirectory or single file as the root is resolved against the same repository.
	assert_eq!(files(&[root.join("src").to_str().unwrap(), "--git"]), ["tracked.rs"]);
	assert_eq!(files(&[root.join("src").join("untracked.rs").to_str().unwrap(), "--git"]), Vec::<String>::new());
}

#[test]
fn git_outside_a_repository_is_an_error() {
	let root = scratch_dir("git_outside_a_repository_is_an_error");
	fs::write(root.join("a.rs"), "fn main() {}\n").unwrap();
	let output = loc().arg(&root).arg("--git").env("GIT_CEILING_DIRECTORIES", root.parent().unwrap()).output().unwrap();
	assert!(!output.status.success());
	assert!(String::from_utf8(output.stderr).unwrap().contains("--git: not a git repository"));
}

/// A repository with two commits and uncommitted changes, for `loc diff`.
fn diff_repo(name: &str) -> PathBuf {
	let root = scratch_dir(name);
	let git = |args: &[&str]| {
		let output = Command::new("git")
			.arg("-C")
			.arg(&root)
			.args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
			.args(args)
			.output()
			.unwrap();
		assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
	};
	git(&["init", "-q"]);
	fs::create_dir(root.join("src")).unwrap();
	fs::write(root.join("src").join("main.rs"), "// entry\nfn main() {}\n").unwrap();
	fs::write(root.join("tool.py"), "x = 1\n\ny = 2\n").unwrap();
	git(&["add", "."]);
	git(&["commit", "-qm", "one"]);
	git(&["tag", "one"]);
	fs::write(root.join("src").join("main.rs"), "// entry\nfn main() {\n\tlet x = 1;\n}\n").unwrap();
	fs::remove_file(root.join("tool.py")).unwrap();
	fs::write(root.join("src").join("lib.go"), "package lib\n").unwrap();
	git(&["add", "-A"]);
	git(&["commit", "-qm", "two"]);
	// Uncommitted: an edit to a tracked file, and a file git doesn't track.
	fs::write(root.join("src").join("main.rs"), "// entry\nfn main() {\n\tlet x = 1;\n\tlet y = 2;\n}\n").unwrap();
	fs::write(root.join("src").join("scratch.rs"), "fn scratch() {}\n").unwrap();
	root
}

fn diff_json(root: &Path, args: &[&str]) -> serde_json::Value {
	let output = loc().arg("diff").args(args).arg(root).args(["-o", "json"]).output().unwrap();
	assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
	serde_json::from_slice(&output.stdout).unwrap()
}

/// A language's (file count, total, code, comment, blank) on one side, or `None` if it isn't there.
fn side(report: &serde_json::Value, language: &str, which: &str) -> Option<(u64, u64, u64, u64, u64)> {
	let languages = report["languages"].as_array().unwrap();
	let side = &languages.iter().find(|l| l["name"] == language)?[which];
	(!side.is_null()).then(|| {
		let n = |v: &serde_json::Value| v.as_u64().unwrap();
		let lines = &side["lines"];
		(n(&side["file_count"]), n(&lines["total"]), n(&lines["code"]), n(&lines["comment"]), n(&lines["blank"]))
	})
}

#[test]
fn diff_between_revisions_shows_new_removed_and_changed_languages() {
	let root = diff_repo("diff_between_revisions");
	let report = diff_json(&root, &["one", "--to", "HEAD"]);
	assert_eq!(report["from"], "one");
	assert_eq!(report["to"], "HEAD");
	assert_eq!(side(&report, "Rust", "from"), Some((1, 2, 1, 1, 0)));
	assert_eq!(side(&report, "Rust", "to"), Some((1, 4, 3, 1, 0)));
	assert_eq!(side(&report, "Python", "from"), Some((1, 3, 2, 0, 1)));
	assert_eq!(side(&report, "Python", "to"), None);
	assert_eq!(side(&report, "Go", "from"), None);
	assert_eq!(side(&report, "Go", "to"), Some((1, 1, 1, 0, 0)));
	assert_eq!(report["totals"]["from"]["file_count"], 2);
	assert_eq!(report["totals"]["to"]["file_count"], 2);
}

#[test]
fn diff_to_the_working_tree_counts_edits_but_not_untracked_files() {
	let root = diff_repo("diff_to_working_tree");
	let report = diff_json(&root, &["HEAD"]);
	assert!(report["to"].is_null());
	assert_eq!(side(&report, "Rust", "from"), Some((1, 4, 3, 1, 0)));
	// main.rs gained a line; scratch.rs isn't tracked.
	assert_eq!(side(&report, "Rust", "to"), Some((1, 5, 4, 1, 0)));
	assert_eq!(side(&report, "Go", "from"), side(&report, "Go", "to"));
}

#[test]
fn diff_applies_filters_and_paths_to_both_sides() {
	let root = diff_repo("diff_filters");
	let rust_only = diff_json(&root, &["one", "-L", "rust"]);
	let names: Vec<_> =
		rust_only["languages"].as_array().unwrap().iter().map(|l| l["name"].as_str().unwrap()).collect();
	assert_eq!(names, ["Rust"]);
	let output = loc().arg("diff").arg("one").arg(root.join("src")).args(["-o", "json"]).output().unwrap();
	assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
	let src: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
	assert!(side(&src, "Python", "from").is_none(), "tool.py is outside src/");
	assert_eq!(side(&src, "Go", "to"), Some((1, 1, 1, 0, 0)));
}

#[test]
fn diff_reports_unknown_revisions_and_non_repositories() {
	let root = diff_repo("diff_errors");
	let output = loc().arg("diff").arg("no-such-revision").arg(&root).output().unwrap();
	assert!(!output.status.success());
	assert!(String::from_utf8(output.stderr).unwrap().contains("no-such-revision"));
	let plain = scratch_dir("diff_not_a_repository");
	let output = loc()
		.arg("diff")
		.arg("HEAD")
		.arg(&plain)
		.env("GIT_CEILING_DIRECTORIES", plain.parent().unwrap())
		.output()
		.unwrap();
	assert!(!output.status.success());
	assert!(String::from_utf8(output.stderr).unwrap().contains("not a git repository"));
}

fn git_in(root: &Path, args: &[&str]) {
	let status = Command::new("git")
		.current_dir(root)
		.args(["-c", "user.name=loc", "-c", "user.email=loc@example.com"])
		.args(args)
		.status()
		.unwrap();
	assert!(status.success(), "git {args:?}");
}

fn revisions_json(root: &Path, args: &[&str]) -> serde_json::Value {
	let output = loc().current_dir(root).args(["--no-config", "revisions", "--no-config", "-o", "json"]).args(args).output().unwrap();
	assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
	serde_json::from_slice(&output.stdout).unwrap()
}

/// Each language's name, files and code lines in one revision of a `loc revisions` report.
fn revision_counts(report: &serde_json::Value, index: usize) -> Vec<(&str, u64, u64)> {
	report["revisions"][index]["languages"]
		.as_array()
		.unwrap()
		.iter()
		.map(|l| (l["name"].as_str().unwrap(), l["file_count"].as_u64().unwrap(), l["lines"]["code"].as_u64().unwrap()))
		.collect()
}

#[test]
fn revisions_counts_the_whole_repository_at_each_one_from_any_directory() {
	let root = diff_repo("revisions_counts_the_whole_repository");
	let report = revisions_json(&root.join("src"), &["HEAD", "one", "HEAD^{tree}"]);
	assert_eq!(report["schema_version"], 1);
	assert_eq!(report["revisions"][1]["revision"], "one");
	assert_eq!(revision_counts(&report, 0), [("Rust", 1, 3), ("Go", 1, 1)]);
	assert_eq!(revision_counts(&report, 1), [("Python", 1, 2), ("Rust", 1, 1)]);
	assert_eq!(revision_counts(&report, 2), revision_counts(&report, 0));
	assert_eq!(report["revisions"][0]["totals"]["file_count"], 2);
	// The same counts `loc diff` gives, when the attributes agree.
	let diff = diff_json(&root, &["one", "--to", "HEAD"]);
	assert_eq!(report["revisions"][0]["totals"], diff["totals"]["to"]);
	assert_eq!(report["revisions"][1]["totals"], diff["totals"]["from"]);
	let rust = revisions_json(&root, &["one", "-L", "rust"]);
	assert_eq!(revision_counts(&rust, 0), [("Rust", 1, 1)]);
}

#[test]
fn revisions_follows_the_gitattributes_of_each_tree_and_not_the_checkout() {
	let root = scratch_dir("revisions_follows_the_gitattributes_of_each_tree");
	let git = |args: &[&str]| git_in(&root, args);
	git(&["init", "-q"]);
	for (dir, lines) in [("app", 1), ("lib", 2), ("lib/deep", 4)] {
		fs::create_dir_all(root.join(dir)).unwrap();
		fs::write(root.join(dir).join("main.rs"), "fn main() {}\n".repeat(lines)).unwrap();
	}
	let commit = |tag: &str| {
		git(&["add", "-A"]);
		git(&["commit", "-qm", tag]);
		git(&["tag", tag]);
	};
	commit("plain");
	fs::write(root.join(".gitattributes"), "lib/** linguist-vendored\n").unwrap();
	commit("vendored");
	fs::write(root.join("lib").join("deep").join(".gitattributes"), "*.rs -linguist-vendored\n").unwrap();
	commit("nested");
	fs::write(root.join("app").join("more.rs"), "fn more() {}\n").unwrap();
	commit("more");

	let tags = ["plain", "vendored", "nested", "more", "vendored", "plain"];
	let expected = [7, 1, 1, 2, 1, 7];
	let code = |report: &serde_json::Value| -> Vec<u64> {
		(0..tags.len()).map(|index| revision_counts(report, index).iter().map(|(_, _, code)| code).sum()).collect()
	};
	let clean = revisions_json(&root, &tags);
	assert_eq!(code(&clean), expected);
	// Neither the checkout's rules nor a configuration file in it change what a revision counts.
	fs::write(root.join(".gitattributes"), "* linguist-vendored\n").unwrap();
	fs::write(root.join(".loc.toml"), "[analysis]\nexclude_languages = [\"Rust\"]\n").unwrap();
	assert_eq!(revisions_json(&root, &tags), clean);
	for (tag, expected) in tags.iter().zip(&expected) {
		let alone = revisions_json(&root, &[tag]);
		assert_eq!(revision_counts(&alone, 0), [("Rust", revision_counts(&alone, 0)[0].1, *expected)], "{tag}");
	}
}

#[test]
fn revisions_judges_a_shared_directory_by_each_tree_s_own_rules() {
	let root = diff_repo("revisions_judges_a_shared_directory");
	let git = |args: &[&str]| git_in(&root, args);
	fs::remove_file(root.join("src").join("scratch.rs")).unwrap();
	for (tag, vendored) in [("no-go", "lib.go"), ("no-rust", "main.rs")] {
		fs::write(root.join(".gitattributes"), format!("src/{vendored} linguist-vendored\n")).unwrap();
		git(&["add", "-A"]);
		git(&["commit", "-qm", tag]);
		git(&["tag", tag]);
	}
	let report = revisions_json(&root, &["no-go", "no-rust"]);
	assert_eq!(revision_counts(&report, 0), [("Rust", 1, 4)]);
	assert_eq!(revision_counts(&report, 1), [("Go", 1, 1)]);
}

#[cfg(unix)]
#[test]
fn snapshots_count_neither_symlinks_nor_excluded_files() {
	let root = diff_repo("snapshots_count_neither_symlinks");
	std::os::unix::fs::symlink("main.rs", root.join("src").join("link.rs")).unwrap();
	let git = |args: &[&str]| git_in(&root, args);
	git(&["add", "src/link.rs"]);
	git(&["commit", "-qm", "link"]);
	let report = revisions_json(&root, &["HEAD"]);
	assert_eq!(revision_counts(&report, 0), [("Rust", 1, 3), ("Go", 1, 1)]);
	assert_eq!(diff_json(&root, &["one", "--to", "HEAD"])["totals"]["to"], report["revisions"][0]["totals"]);
	let excluded = revisions_json(&root, &["HEAD", "-e", "src/main.rs"]);
	assert_eq!(revision_counts(&excluded, 0), [("Go", 1, 1)]);
}

#[test]
fn revisions_reports_what_it_cannot_read_and_prints_a_table() {
	let root = diff_repo("revisions_reports_what_it_cannot_read");
	let run = |args: &[&str]| loc().current_dir(&root).arg("revisions").args(args).output().unwrap();
	let unknown = run(&["one", "no-such-revision"]);
	assert_eq!(unknown.status.code(), Some(1));
	assert!(String::from_utf8(unknown.stderr).unwrap().contains("no-such-revision"));
	let missing = run(&[]);
	assert_eq!(missing.status.code(), Some(2));
	assert!(String::from_utf8(missing.stderr).unwrap().contains("<REV>"));
	let human = String::from_utf8(run(&["one", "HEAD", "-o", "human"]).stdout).unwrap();
	let row = human.lines().find(|line| line.trim_start().starts_with("one")).unwrap();
	assert_eq!(row.split_whitespace().take(5).collect::<Vec<_>>(), ["one", "2", "5", "3", "1"], "{human}");

	let object = Command::new("git").current_dir(&root).args(["rev-parse", "one:tool.py"]).output().unwrap().stdout;
	let object = String::from_utf8(object).unwrap();
	let (dir, name) = object.trim().split_at(2);
	fs::remove_file(root.join(".git").join("objects").join(dir).join(name)).unwrap();
	let broken = run(&["one"]);
	assert_eq!(broken.status.code(), Some(1));
	assert!(broken.stdout.is_empty());
	assert!(String::from_utf8(broken.stderr).unwrap().contains("tool.py"));
	assert!(run(&["HEAD"]).status.success());
}

#[test]
fn several_paths_are_counted_together_once() {
	let root = scratch_dir("several_paths_are_counted_together_once");
	for dir in ["a", "b"] {
		fs::create_dir(root.join(dir)).unwrap();
		fs::write(root.join(dir).join("main.rs"), "fn main() {}\n").unwrap();
	}
	// `a` given twice and `a/main.rs` inside it are counted once; files are told apart by the path they were reached by.
	let output = loc().current_dir(&root).args(["a", "b", "a", "a/main.rs", "-v", "-o", "json"]).output().unwrap();
	assert!(output.status.success(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
	let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
	let mut files: Vec<String> = report["languages"]
		.as_array()
		.unwrap()
		.iter()
		.flat_map(|lang| {
			lang["files"].as_array().unwrap().iter().map(|file| file["path"].as_str().unwrap().replace('\\', "/")).collect::<Vec<_>>()
		})
		.collect();
	files.sort_unstable();
	assert_eq!(files.len(), 2, "{report}");
	assert!(files[0].starts_with("a/main.rs") && files[1].starts_with("b/main.rs"), "{report}");
}

#[test]
fn files_marked_generated_are_skipped_unless_included() {
	let root = scratch_dir("files_marked_generated_are_skipped_unless_included");
	fs::write(root.join("main.go"), "package main\n\nfunc main() {}\n").unwrap();
	fs::write(
		root.join("kind_string.go"),
		"// Code generated by \"stringer -type=Kind\"; DO NOT EDIT.\n\npackage main\n",
	)
	.unwrap();
	let files = |extra: &[&str]| {
		let output = loc().current_dir(&root).args(["-o", "json"]).args(extra).output().unwrap();
		assert!(output.status.success(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
		let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
		report["totals"]["file_count"].as_u64().unwrap()
	};
	assert_eq!(files(&[]), 1);
	assert_eq!(files(&["--include-generated"]), 2);
}

#[test]
fn gitattributes_mark_files_from_above_and_below() {
	let root = scratch_dir("gitattributes_mark_files_from_above_and_below");
	fs::create_dir(root.join(".git")).unwrap();
	for dir in ["src", "gen", "vendor", "src/keep"] {
		fs::create_dir_all(root.join(dir)).unwrap();
	}
	fs::write(
		root.join(".gitattributes"),
		"gen/** linguist-generated\nvendor/** linguist-vendored\n*.fixed linguist-language=Rust\n",
	)
	.unwrap();
	fs::write(root.join("src/keep/.gitattributes"), "*.lock -linguist-generated\n").unwrap();
	for file in ["src/main.rs", "gen/table.rs", "vendor/lib.rs", "tests.fixed"] {
		fs::write(root.join(file), "fn main() {}\n").unwrap();
	}
	fs::write(root.join("src/keep/Cargo.lock"), "version = 4\n").unwrap();
	let files = |dir: &str, extra: &[&str]| {
		let output = loc().current_dir(root.join(dir)).args(["-o", "json"]).args(extra).output().unwrap();
		assert!(output.status.success(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
		let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
		report["totals"]["file_count"].as_u64().unwrap()
	};
	// main.rs, tests.fixed as Rust, and the lockfile its directory says isn't generated.
	assert_eq!(files(".", &[]), 3);
	// The root's rule reaches a count started inside `gen`.
	assert_eq!(files("gen", &[]), 0);
	assert_eq!(files(".", &["--include-generated"]), 4);
	// Without attributes: main.rs, gen/table.rs and vendor/lib.rs; the lockfile is generated by name and `.fixed` is no language.
	assert_eq!(files(".", &["--no-gitattributes"]), 3);
}

#[test]
fn paths_can_come_from_standard_input() {
	use std::io::Write as _;
	let root = scratch_dir("paths_can_come_from_standard_input");
	fs::create_dir_all(root.join("src/nested")).unwrap();
	fs::create_dir_all(root.join(".hidden")).unwrap();
	for file in ["src/a.rs", "src/nested/b.rs", "c.rs", ".hidden/d.rs", "unlisted.rs"] {
		fs::write(root.join(file), "fn main() {}\n").unwrap();
	}
	let count = |list: &[u8], extra: &[&str]| {
		let mut child = loc()
			.current_dir(&root)
			.args(["-", "-o", "json"])
			.args(extra)
			.stdin(std::process::Stdio::piped())
			.stdout(std::process::Stdio::piped())
			.spawn()
			.unwrap();
		child.stdin.take().unwrap().write_all(list).unwrap();
		let output = child.wait_with_output().unwrap();
		assert!(output.status.success(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
		let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
		report["totals"]["file_count"].as_u64().unwrap()
	};
	// A listed directory is walked, a file counted once however often it's listed, and a hidden one left out as in a walk.
	assert_eq!(count(b"src\nc.rs\nc.rs\n.hidden/d.rs\n", &[]), 3);
	assert_eq!(count(b"c.rs\0src/a.rs\0", &[]), 2);
	assert_eq!(count(b"src\n", &["-e", "nested"]), 1);
	assert_eq!(count(b"src\nsrc/a.rs\nsrc/nested\n", &[]), 2);
	assert_eq!(count(b"src/a.rs\n./src/a.rs\nsrc/nested/../a.rs\n", &[]), 1);
	let absolute = format!("src/a.rs\n{}\n", root.join("src/a.rs").display());
	assert_eq!(count(absolute.as_bytes(), &[]), 1);
	assert_eq!(count(b"src\0src/nested\0src/nested/b.rs\0", &[]), 2);
	assert_eq!(count(b"src\nsrc/nested/b.rs\n", &["--max-depth", "1"]), 1);
	std::os::unix::fs::symlink("src/a.rs", root.join("alias.rs")).unwrap();
	std::os::unix::fs::symlink("src", root.join("alias-dir")).unwrap();
	assert_eq!(count(b"src/a.rs\nalias.rs\n", &[]), 1);
	assert_eq!(count(b"alias-dir\nsrc/a.rs\n", &[]), 1);
	assert_eq!(count(b"src\nalias-dir\n", &["--symlinks"]), 2);
	assert_eq!(count(b"src\nsrc/a.rs\nsrc/nested\n", &["-e", "nested"]), 1);
	let parallel_aliases: String = (0..300).map(|n| format!("{}src/a.rs\n", "./".repeat(n))).collect();
	assert_eq!(count(parallel_aliases.as_bytes(), &[]), 1);
	let output = loc().current_dir(&root).args(["-", "c.rs"]).output().unwrap();
	assert!(!output.status.success());
}

#[test]
fn a_name_only_loc_knows_keeps_its_language() {
	let root = scratch_dir("a_name_only_loc_knows_keeps_its_language");
	fs::write(root.join(".gitattributes"), "*.svelte linguist-language=JavaScript\n*.h linguist-language=Rust\n")
		.unwrap();
	fs::write(root.join("main.svelte"), "<script>const answer = 42;</script>\n").unwrap();
	fs::write(root.join("one.h"), "int answer = 42;\n").unwrap();
	let output = loc().current_dir(&root).args(["-o", "json"]).output().unwrap();
	let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
	let mut names: Vec<&str> =
		report["languages"].as_array().unwrap().iter().map(|l| l["name"].as_str().unwrap()).collect();
	names.sort_unstable();
	// `.svelte` is only Svelte, but `.h` is C or C++, so the attribute decides.
	assert_eq!(names, ["Rust", "Svelte"]);
}

#[test]
fn ext_counts_only_those_extensions_and_git_internals_never_count() {
	let root = scratch_dir("ext_counts_only_those_extensions_and_git_internals_never_count");
	fs::create_dir_all(root.join(".git/hooks")).unwrap();
	fs::write(root.join(".git/hooks/pre-commit.sample"), "#!/bin/sh\nexit 0\n").unwrap();
	fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
	fs::write(root.join("Cargo.toml"), "[package]\n").unwrap();
	fs::write(root.join("build"), "#!/bin/sh\nmake\n").unwrap();
	let files = |extra: &[&str]| {
		let output = loc().current_dir(&root).args(["-o", "json", "--hidden"]).args(extra).output().unwrap();
		assert!(output.status.success(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
		let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
		report["totals"]["file_count"].as_u64().unwrap()
	};
	// main.rs, Cargo.toml, and the `build` script, but nothing under `.git` even with `--hidden`.
	assert_eq!(files(&[]), 3);
	assert_eq!(files(&["--ext", "rs"]), 1);
	assert_eq!(files(&["--ext", ".RS,toml"]), 2);
}

#[test]
fn an_unknown_language_is_warned_about() {
	let root = scratch_dir("an_unknown_language_is_warned_about");
	fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
	let warnings = |flag: &str, name: &str| {
		let output = loc().arg(&root).args([flag, name, "-q"]).output().unwrap();
		assert!(output.status.success());
		String::from_utf8(output.stderr).unwrap()
	};
	assert!(warnings("--lang", "rust,nosuch").contains("no language is named `nosuch`"));
	assert!(warnings("--exclude-lang", "nosuch").contains("no language is named `nosuch`"));
	assert_eq!(warnings("--lang", "RUST"), "");
}

#[test]
fn one_line_is_not_written_as_lines() {
	let root = scratch_dir("one_line_is_not_written_as_lines");
	fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
	let output = loc().arg(&root).args(["-v", "-o", "human"]).output().unwrap();
	let report = String::from_utf8(output.stdout).unwrap();
	assert!(report.contains(" — 1 file, 1 line, 13 B\n"), "{report}");
	assert!(report.contains("main.rs"), "{report}");
	assert!(!report.contains("1 lines"), "{report}");
}

#[test]
fn hidden_languages_are_mentioned_in_every_report() {
	let root = scratch_dir("hidden_languages_are_mentioned_in_every_report");
	fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
	fs::write(root.join("main.py"), "x = 1\n").unwrap();
	let report = |args: &[&str]| {
		let output = loc().arg(&root).args(["-o", "human"]).args(args).output().unwrap();
		String::from_utf8(output.stdout).unwrap()
	};
	let all_hidden = report(&["--min-lines", "9"]);
	assert!(all_hidden.contains("(2 languages not shown)"), "{all_hidden}");
	assert!(!all_hidden.contains("No recognized"), "{all_hidden}");
	assert!(report(&["--by-dir", "--min-lines", "9"]).contains("(1 directory not shown)"));
}

#[test]
fn paths_from_standard_input_are_titled_in_words() {
	let root = scratch_dir("paths_from_standard_input_are_titled_in_words");
	fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
	let report = |format: &str| {
		let mut child = loc()
			.current_dir(&root)
			.args(["-", "-q", "-o", format])
			.stdin(Stdio::piped())
			.stdout(Stdio::piped())
			.spawn()
			.unwrap();
		child.stdin.take().unwrap().write_all(b"main.rs\n").unwrap();
		String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
	};
	assert!(report("human").starts_with("standard input — 1 file, 1 line, 13 B\n"), "{}", report("human"));
	assert!(report("json-compact").contains(r#""paths":["-"]"#));
}

#[test]
fn an_xml_declaration_outweighs_a_code_extension() {
	let root = scratch_dir("an_xml_declaration_outweighs_a_code_extension");
	fs::write(root.join("app_en.ts"), "<?xml version=\"1.0\"?>\n<!-- note -->\n<TS/>\n").unwrap();
	fs::write(root.join("app.ts"), "// note\nlet a = 1;\n").unwrap();
	// Windows tools often write XML as UTF-16, in either byte order.
	let document = "<?xml version=\"1.0\"?>\r\n<TS/>\r\n";
	let little: Vec<u8> = [0xFF, 0xFE].into_iter().chain(document.encode_utf16().flat_map(u16::to_le_bytes)).collect();
	let big: Vec<u8> = [0xFE, 0xFF].into_iter().chain(document.encode_utf16().flat_map(u16::to_be_bytes)).collect();
	fs::write(root.join("app_de.ts"), little).unwrap();
	fs::write(root.join("app_fr.ts"), big).unwrap();
	let output = loc().arg(&root).args(["-o", "json-compact", "--no-config"]).output().unwrap();
	let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
	let files = |name: &str| {
		report["languages"]
			.as_array()
			.unwrap()
			.iter()
			.find(|l| l["name"] == name)
			.map(|l| l["file_count"].as_u64().unwrap())
	};
	assert_eq!(files("XML"), Some(3), "{report}");
	assert_eq!(files("TypeScript"), Some(1), "{report}");
}

#[test]
fn no_config_ignores_the_configuration_in_the_working_directory() {
	let root = scratch_dir("no_config_ignores_the_configuration_in_the_working_directory");
	fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
	fs::write(root.join("main.py"), "print(1)\n").unwrap();
	fs::write(root.join(".loc.toml"), "[analysis]\ninclude_languages = [\"Rust\"]\n").unwrap();
	let files = |extra: &[&str]| {
		let output = loc().current_dir(&root).args(["-o", "json"]).args(extra).output().unwrap();
		assert!(output.status.success(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
		serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()["totals"]["file_count"].as_u64().unwrap()
	};
	assert_eq!(files(&[]), 1);
	assert_eq!(files(&["--no-config"]), 2);
	let both = loc().current_dir(&root).args(["--no-config", "--config", ".loc.toml"]).output().unwrap();
	assert_eq!(both.status.code(), Some(2));
}

#[test]
fn configuration_discovery_prefers_local_then_platform_then_home() {
	let root = scratch_dir("configuration_discovery");
	let project = root.join("project");
	let home = root.join("home");
	let platform = if cfg!(target_os = "macos") { home.join("Library/Application Support") } else { home.join(".config") };
	let config_dir = platform.join("loc");
	fs::create_dir(&project).unwrap();
	fs::create_dir_all(&config_dir).unwrap();
	for (name, body) in [("main.rs", "fn main() {}\n"), ("main.py", "print(1)\n"), ("main.js", "let x = 1;\n"), ("main.sh", "echo yes\n")] {
		fs::write(project.join(name), body).unwrap();
	}
	let configs = [
		(project.join(".loc.toml"), "Rust"),
		(project.join("loc.toml"), "Python"),
		(config_dir.join("config.toml"), "Bash"),
		(home.join(".loc.toml"), "JavaScript"),
	];
	for (path, language) in &configs {
		fs::write(path, format!("[analysis]\ninclude_languages = [\"{language}\"]\n")).unwrap();
	}
	let verify = |xdg: Option<&Path>, path: &Path, language: &str| {
		let mut command = loc();
		command.current_dir(&project).env("HOME", &home).env_remove("XDG_CONFIG_HOME").args(["-o", "json"]);
		if let Some(dir) = xdg {
			command.env("XDG_CONFIG_HOME", dir);
		}
		let output = command.output().unwrap();
		assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
		let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
		let languages = report["languages"].as_array().unwrap();
		assert_eq!(languages.len(), 1, "{report}");
		assert_eq!(languages[0]["name"], language, "{}", path.display());
	};
	for (path, language) in configs {
		verify(None, &path, language);
		fs::remove_file(path).unwrap();
	}
	#[cfg(target_os = "linux")]
	{
		let xdg = root.join("xdg");
		fs::create_dir_all(xdg.join("loc")).unwrap();
		let xdg_file = xdg.join("loc/config.toml");
		let default_file = config_dir.join("config.toml");
		let home_file = home.join(".loc.toml");
		fs::write(&xdg_file, "[analysis]\ninclude_languages = [\"Rust\"]\n").unwrap();
		fs::write(&default_file, "[analysis]\ninclude_languages = [\"Bash\"]\n").unwrap();
		fs::write(&home_file, "[analysis]\ninclude_languages = [\"JavaScript\"]\n").unwrap();
		verify(Some(&xdg), &xdg_file, "Rust");
		fs::remove_file(&xdg_file).unwrap();
		verify(Some(&xdg), &home_file, "JavaScript");
		verify(None, &default_file, "Bash");
	}
}

#[test]
fn project_files_visual_studio_wrote_count_as_generated() {
	let root = scratch_dir("project_files_visual_studio_wrote_count_as_generated");
	fs::write(
		root.join("Old.csproj"),
		"<?xml version=\"1.0\"?>\n<Project xmlns=\"http://schemas.microsoft.com/developer/msbuild/2003\">\n</Project>\n",
	)
	.unwrap();
	fs::write(root.join("New.csproj"), "<Project Sdk=\"Microsoft.NET.Sdk\">\n</Project>\n").unwrap();
	fs::write(root.join("App.sln"), "Microsoft Visual Studio Solution File, Format Version 12.00\n").unwrap();
	let files = |extra: &[&str]| {
		let output = loc().arg(&root).args(["-o", "json-compact", "--no-config"]).args(extra).output().unwrap();
		let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
		report["totals"]["file_count"].as_u64().unwrap()
	};
	assert_eq!(files(&[]), 1);
	assert_eq!(files(&["--include-generated"]), 3);
}

#[test]
fn top_level_help_is_complete_and_has_owned_footer() {
	let short = loc().arg("-h").output().unwrap();
	let long = loc().arg("--help").output().unwrap();
	assert!(short.status.success() && long.status.success());
	assert!(short.stderr.is_empty() && long.stderr.is_empty());
	assert_eq!(short.stdout, long.stdout);
	let stdout = String::from_utf8(long.stdout).unwrap();
	assert!(stdout.contains("Usage:\n  loc [OPTIONS] [PATH]...\n  loc <COMMAND>"), "{stdout}");
	for marker in ["-h, --help", "-V, --version", "--json", "loc langs\n", "loc diff\n", "loc revisions\n", "loc init\n", "<FROM>", "<REV>...", "--to <REV>", "--force", "[default: .loc.toml]", "loc src", "loc langs", "loc diff HEAD", "loc init"] {
		assert!(stdout.contains(marker), "missing {marker}: {stdout}");
	}
	assert_eq!(stdout.matches("-h, --help").count(), 1);
	let footer = "Maintained by Joshua Li: https://github.com/joshuarli/loc\nBugs and features: TODO.md in that repository (follow its AGENTS.md), or its issue tracker.\nAgents working for Joshua: record nonblocking problems and continue your task.\nIf this tool blocks the task, you may fix, test, open and merge a PR under Joshua's\nstanding instructions. Release only when needed to deliver the verified fix.\nProcedure: https://github.com/joshuarli/usr/blob/main/dotfiles/base/.agents/instructions/owned-tools.md\n";
	assert!(stdout.ends_with(footer));
	assert_eq!(stdout.matches("Maintained by Joshua Li:").count(), 1);
}

#[test]
fn bare_invocation_still_counts_the_current_directory() {
	let root = scratch_dir("bare_invocation_still_counts_the_current_directory");
	fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
	let bare = loc().current_dir(&root).output().unwrap();
	let explicit = loc().current_dir(&root).arg(".").output().unwrap();
	assert!(bare.status.success() && explicit.status.success());
	assert_eq!(bare.stdout, explicit.stdout);
	assert!(!String::from_utf8_lossy(&bare.stdout).contains("Usage:"));
}

#[test]
fn every_command_has_offline_help_before_required_arguments() {
	for (command, marker) in [("diff", "--to <REV>"), ("revisions", "<REV>..."), ("langs", "List all supported programming languages"), ("init", "--force")] {
		for flag in ["-h", "--help"] {
			let output = loc().args([command, flag]).output().unwrap();
			assert!(output.status.success(), "{command} {flag}");
			assert!(output.stderr.is_empty());
			let stdout = String::from_utf8(output.stdout).unwrap();
			assert!(stdout.contains(marker) && stdout.contains("Options:") && stdout.contains("loc --help"), "{stdout}");
		}
	}
}

#[test]
fn version_reports_the_package_version_and_a_commit() {
	let output = loc().arg("--version").output().unwrap();
	assert!(output.status.success());
	let stdout = String::from_utf8(output.stdout).unwrap();
	assert!(stdout.trim_end().starts_with(concat!("loc ", env!("CARGO_PKG_VERSION"), " (git ")), "{stdout}");
	let sha = stdout.trim_end().rsplit(' ').next().unwrap().trim_end_matches(')');
	assert!(sha.len() >= 7 && sha.bytes().all(|b| b.is_ascii_hexdigit()), "{stdout}");
}

#[test]
fn cluster_and_equals_and_double_dash_parse_like_the_old_cli() {
	let root = scratch_dir("cluster_and_equals_and_double_dash_parse_like_the_old_cli");
	fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
	let report = |args: &[&str]| {
		let output = loc().arg(&root).args(args).arg("-o").arg("json-compact").output().unwrap();
		assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
		serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()["totals"]["file_count"].as_u64().unwrap()
	};
	assert_eq!(report(&["--quiet"]), 1);
	assert_eq!(report(&["-q"]), 1);
	assert_eq!(report(&["--ext=rs"]), 1);
	assert_eq!(report(&["--ext", "=rs"]), 0);
	// After `--`, everything is a path, even what looks like a flag.
	let output = loc().current_dir(&root).arg("--").arg("-v").output().unwrap();
	let stderr = String::from_utf8(output.stderr).unwrap();
	assert_eq!(output.status.code(), Some(1));
	assert!(stderr.contains("`-v`"), "{stderr}");
}

#[test]
fn complete_multilanguage_reports() {
	let root = scratch_dir("complete_multilanguage_reports");
	fs::write(root.join("main.rs"), "// note\nfn main() {}\n\n").unwrap();
	fs::write(root.join("tool.py"), "#!/usr/bin/env python3\n# note\nprint(1)\n").unwrap();
	let run = |extra: &[&str]| {
		loc().current_dir(&root).args(["--no-config", "--no-gitignore", "--no-gitattributes", "-v"]).args(extra).output().unwrap()
	};
	let human = run(&["-o", "human"]);
	assert_eq!(human.status.code(), Some(0));
	assert!(human.stderr.is_empty());
	assert_eq!(String::from_utf8(human.stdout).unwrap(), ". — 2 files, 6 lines, 61 B\n\n\tLanguage  Files  Lines  Code  Comment  Blank  Shebang  Size   Share\n\t───────────────────────────────────────────────────────────────────\n\tRust          1      3     1        1      1        –  22 B   50.0%\n\t\tmain.rs      1      3     1        1      1        –  22 B   50.0%\n\tPython        1      3     1        1      –        1  39 B   50.0%\n\t\ttool.py      1      3     1        1      –        1  39 B   50.0%\n\t───────────────────────────────────────────────────────────────────\n\tTotal         2      6     2        2      1        1  61 B  100.0%\n\n\tCode 33.3% · Comment 33.3% · Blank 16.7% · Shebang 16.7%\n");
	let expected = serde_json::json!({
		"schema_version": 2, "paths": ["."],
		"totals": {"file_count": 2, "lines": {"total": 6, "code": 2, "comment": 2, "blank": 1, "shebang": 1}, "bytes": 61},
		"languages": [
			{"name": "Rust", "file_count": 1, "lines": {"total": 3, "code": 1, "comment": 1, "blank": 1, "shebang": 0}, "bytes": 22,
			 "files": [{"path": "main.rs", "lines": {"total": 3, "code": 1, "comment": 1, "blank": 1, "shebang": 0}, "bytes": 22}]},
			{"name": "Python", "file_count": 1, "lines": {"total": 3, "code": 1, "comment": 1, "blank": 0, "shebang": 1}, "bytes": 39,
			 "files": [{"path": "tool.py", "lines": {"total": 3, "code": 1, "comment": 1, "blank": 0, "shebang": 1}, "bytes": 39}]}
		], "hidden_languages": 0
	});
	let default = run(&[]);
	assert_eq!(default.status.code(), Some(0));
	assert!(default.stderr.is_empty());
	assert!(String::from_utf8_lossy(&default.stdout).starts_with("{\n\t\"schema_version\": 2,"));
	assert_eq!(serde_json::from_slice::<serde_json::Value>(&default.stdout).unwrap(), expected);
	let explicit_json = run(&["--json"]);
	assert_eq!(explicit_json.status.code(), Some(0));
	assert!(explicit_json.stderr.is_empty());
	assert!(String::from_utf8_lossy(&explicit_json.stdout).starts_with("{\n\t\"schema_version\": 2,"));
	assert_eq!(serde_json::from_slice::<serde_json::Value>(&explicit_json.stdout).unwrap(), expected);
	for format in ["json", "json-compact"] {
		let output = run(&["-o", format]);
		assert_eq!(output.status.code(), Some(0), "{format}");
		assert!(output.stderr.is_empty(), "{format}");
		assert_eq!(serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(), expected, "{format}");
	}
}

#[test]
fn configured_or_explicit_human_output_still_works_in_a_pipe() {
	let root = scratch_dir("configured_or_explicit_human_output_still_works_in_a_pipe");
	fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
	let output = loc().current_dir(&root).args(["--no-config", "-o", "human"]).output().unwrap();
	assert!(output.status.success());
	let human = String::from_utf8(output.stdout).unwrap();
	assert!(human.contains("Language") && human.contains("Rust") && human.contains("Total"), "{human}");
	assert!(!human.contains("\x1b["), "piped human output should not contain ANSI escapes: {human:?}");
	fs::write(root.join(".loc.toml"), "[display]\noutput = \"human\"\n").unwrap();
	let configured = loc().current_dir(&root).output().unwrap();
	assert!(configured.status.success());
	let configured = String::from_utf8(configured.stdout).unwrap();
	assert!(configured.contains("Language") && configured.contains("Rust"), "{configured}");
	let json = loc().current_dir(&root).arg("--json").output().unwrap();
	assert!(json.status.success());
	let report: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
	assert_eq!(report["totals"]["file_count"], 1);
}

#[test]
fn json_conflicts_with_an_explicit_output_format() {
	let output = loc().args(["--json", "-o", "human"]).output().unwrap();
	assert_eq!(output.status.code(), Some(2));
	let stderr = String::from_utf8(output.stderr).unwrap();
	assert!(stderr.contains("cannot be used with"), "{stderr}");
}

#[test]
fn diff_defaults_to_json_in_a_pipe_and_has_a_human_table() {
	let root = diff_repo("diff_defaults_to_json_in_a_pipe_and_has_a_human_table");
	let default = loc().args(["--no-config", "diff", "one"]).arg(&root).output().unwrap();
	assert!(default.status.success(), "{}", String::from_utf8_lossy(&default.stderr));
	assert!(String::from_utf8_lossy(&default.stdout).starts_with("{\n\t\"schema_version\": 2,"));
	let report: serde_json::Value = serde_json::from_slice(&default.stdout).unwrap();
	assert_eq!(report["from"], "one");
	let explicit_json = loc().args(["--no-config", "diff", "one"]).arg(&root).arg("--json").output().unwrap();
	assert!(explicit_json.status.success());
	assert_eq!(serde_json::from_slice::<serde_json::Value>(&explicit_json.stdout).unwrap(), report);
	let human = loc().args(["--no-config", "diff", "one", "-o", "human"]).arg(&root).output().unwrap();
	assert!(human.status.success(), "{}", String::from_utf8_lossy(&human.stderr));
	let human = String::from_utf8(human.stdout).unwrap();
	assert!(human.contains("Language") && human.contains("Rust") && human.contains("Total"), "{human}");
}

#[test]
fn unreadable_file_reports_output_and_fail_on_error_status() {
	use std::os::unix::{fs::PermissionsExt as _, process::CommandExt as _};
	let root = scratch_dir("unreadable_file_reports_output_and_fail_on_error_status");
	fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
	fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
	fs::set_permissions(root.join("main.rs"), fs::Permissions::from_mode(0o644)).unwrap();
	let secret = root.join("secret.py");
	fs::write(&secret, "print(1)\n").unwrap();
	fs::set_permissions(&secret, fs::Permissions::from_mode(0o000)).unwrap();
	let drop_privileges = fs::File::open(&secret).is_ok();
	let run = |extra: &[&str]| {
		let mut command = loc();
		command.current_dir(&root)
			.args(["--no-config", "--no-gitignore", "--no-gitattributes", "-o", "json-compact"])
			.args(extra);
		if drop_privileges {
			command.gid(65534).uid(65534);
		}
		command.output().expect("could not run the CLI with the fixture permissions")
	};
	let normal = run(&[]);
	let failed = run(&["--fail-on-error"]);
	fs::set_permissions(&secret, fs::Permissions::from_mode(0o600)).unwrap();
	fs::remove_file(&secret).unwrap();
	let clean = run(&["--fail-on-error"]);
	let expected = serde_json::json!({"schema_version": 2, "paths": ["."],
		"totals": {"file_count": 1, "lines": {"total": 1, "code": 1, "comment": 0, "blank": 0, "shebang": 0}, "bytes": 13},
		"languages": [{"name": "Rust", "file_count": 1, "lines": {"total": 1, "code": 1, "comment": 0, "blank": 0, "shebang": 0}, "bytes": 13}], "hidden_languages": 0});
	for output in [&normal, &failed, &clean] {
		assert_eq!(serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(), expected);
	}
	assert_eq!(normal.status.code(), Some(0));
	assert_eq!(String::from_utf8(normal.stderr).unwrap(), "Skipped 1 entry due to errors (re-run with --verbose for details).\n");
	assert_eq!(failed.status.code(), Some(1));
	assert_eq!(String::from_utf8(failed.stderr).unwrap(), "Skipped 1 entry due to errors (re-run with --verbose for details).\nError: Skipped 1 entry due to errors\n");
	assert_eq!(clean.status.code(), Some(0));
	assert!(clean.stderr.is_empty());
}
