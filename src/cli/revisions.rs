use std::{
	collections::HashSet,
	ffi::OsString,
	io::{self, IsTerminal as _, Write as _},
	path::Path,
};

use anyhow::Result;
use lexopt::Parser;

use super::{
	analyze::{self, FormatArgs, SourceArgs, ids},
	command::{self, CommandSpec, Flow, PositionalSpec},
	error::CliError,
};
use crate::{
	analysis::count_revisions,
	display::{OutputFormat, ViewOptions},
};

const REV_POSITIONAL: PositionalSpec = PositionalSpec {
	name: "REV",
	required: true,
	repeatable: true,
	help: "The revisions to count: commits, trees, tags or branches",
};

pub static REVISIONS_SPEC: CommandSpec = CommandSpec {
	description: "Count lines in several versions of the current git repository: totals as text, and each language as JSON",
	example: &["loc", "revisions", "HEAD~1", "HEAD"],
	options: &[
		analyze::CONFIG,
		analyze::NO_CONFIG,
		analyze::INCLUDE_GENERATED,
		analyze::MAX_DEPTH,
		analyze::HIDDEN,
		analyze::EXCLUDE,
		analyze::INCLUDE_LANG,
		analyze::EXCLUDE_LANG,
		analyze::EXT,
		analyze::NUMBER_STYLE,
		analyze::SIZE_STYLE,
		analyze::INDENT,
		analyze::OUTPUT,
		analyze::JSON,
	],
	positionals: &[REV_POSITIONAL],
	subcommands: &[],
	conflicts: &[
		(ids::NO_CONFIG, ids::CONFIG),
		(ids::INCLUDE_LANG, ids::EXCLUDE_LANG),
		(ids::OUTPUT, ids::JSON),
	],
	note: Some(
		"The whole repository is counted, wherever in it the command runs. Each version follows the .gitattributes files in its own tree, not the working tree's, so its counts are the same from any checkout.",
	),
};

/// Arguments for `loc revisions`.
#[derive(Default)]
pub struct RevisionsArgs {
	pub revisions: Vec<String>,
	pub source: SourceArgs,
	pub format: FormatArgs,
}

pub(super) fn run(full_name: &str, argv: Vec<OsString>) -> std::process::ExitCode {
	super::exit_with(parse(full_name, argv), |args, seen| execute(&args, &seen))
}

pub(super) fn parse(full_name: &str, argv: Vec<OsString>) -> Result<Flow<RevisionsArgs>, CliError> {
	let flow = command::parse_command(
		&REVISIONS_SPEC,
		full_name,
		RevisionsArgs::default(),
		Parser::from_iter(argv),
		false,
		|option, args, raw| analyze::apply_shared(option, &mut args.source, &mut args.format, raw),
		|args, value| {
			args.revisions
				.push(value.into_string().map_err(|_| CliError::new("a <REV> requires a value in valid UTF-8"))?);
			Ok(())
		},
	)?;
	if matches!(&flow, Flow::Done(args, _) if args.revisions.is_empty()) {
		return Err(CliError::new("missing required argument <REV>"));
	}
	Ok(flow)
}

pub fn execute(args: &RevisionsArgs, seen: &HashSet<&'static str>) -> Result<()> {
	let config = super::merge::merge_revisions_config(super::merge::base_config(&args.source)?, args, seen)?;
	let counted = count_revisions(Path::new("."), &args.revisions, &config.analysis)?;
	let is_terminal = io::stdout().is_terminal();
	let output = OutputFormat::resolve(config.display.output, is_terminal);
	let mut view_options: ViewOptions = (&config).into();
	view_options.color = super::color_enabled(output, is_terminal, std::env::var_os("NO_COLOR").as_deref());
	let mut stdout = io::BufWriter::new(io::stdout().lock());
	crate::display::write_revisions(output, &args.revisions, &counted, view_options, &mut stdout)?;
	stdout.flush()?;
	Ok(())
}
