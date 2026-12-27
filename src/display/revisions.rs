//! Output for `loc revisions`: each revision's counts, as text or JSON.

use std::{cmp::Reverse, io::Write};

use anyhow::Result;
use serde::Serialize;

use super::{
	FormatterContext, OutputFormat, ViewOptions,
	diff::Side,
	table::{self, Row, Table, Tone},
};
use crate::analysis::AnalysisResults;

/// Version of the `loc revisions` JSON shape, raised whenever a field is renamed, removed or changes meaning.
const SCHEMA_VERSION: u32 = 1;

#[derive(Serialize)]
struct Report<'a> {
	schema_version: u32,
	/// In the order the revisions were given.
	revisions: Vec<Revision<'a>>,
}

#[derive(Serialize)]
struct Revision<'a> {
	revision: &'a str,
	totals: Side,
	/// Most lines first.
	languages: Vec<Language>,
}

#[derive(Serialize)]
struct Language {
	name: &'static str,
	#[serde(flatten)]
	counts: Side,
}

/// Write the counts of `names`, in the same order.
///
/// # Errors
///
/// Returns an error if writing fails.
pub fn write_revisions(
	format: OutputFormat,
	names: &[String],
	counted: &[AnalysisResults],
	options: ViewOptions,
	writer: &mut dyn Write,
) -> Result<()> {
	let pretty = match format {
		OutputFormat::Human => return write_human(names, counted, options, writer),
		OutputFormat::Json => true,
		OutputFormat::JsonCompact => false,
	};
	let revisions = names
		.iter()
		.zip(counted)
		.map(|(revision, results)| {
			let mut languages: Vec<Language> = results
				.languages()
				.map(|(language, stats)| Language { name: language.name, counts: Side::of_language(stats) })
				.collect();
			languages.sort_by_key(|language| (Reverse(language.counts.lines.total), language.name));
			Revision { revision, totals: Side::of_all(results), languages }
		})
		.collect();
	super::json::write_value(&Report { schema_version: SCHEMA_VERSION, revisions }, options, writer, pretty)
}

fn write_human(
	names: &[String],
	counted: &[AnalysisResults],
	options: ViewOptions,
	writer: &mut dyn Write,
) -> Result<()> {
	let ctx = FormatterContext::new(options);
	let headers = ["Revision", "Files", "Lines", "Code", "Comment", "Blank", "Shebang", "Size"].map(str::to_owned).to_vec();
	let rows = names
		.iter()
		.zip(counted)
		.map(|(name, results)| {
			let Side { file_count, lines, bytes } = Side::of_all(results);
			let numbers = [file_count, lines.total, lines.code, lines.comment, lines.blank, lines.shebang];
			let mut cells: Vec<String> = numbers.into_iter().map(|value| ctx.number(value)).collect();
			cells.push(ctx.size(bytes));
			Row::new(name.clone(), cells, Tone::Normal)
		})
		.collect();
	table::write_table(writer, &ctx.indent(1), &Table::new(headers, rows, None), options.color)?;
	Ok(())
}
