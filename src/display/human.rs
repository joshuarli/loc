use std::{io::Write, path::PathBuf};

use anyhow::Result;

use super::{
	FormatterContext, OutputFormatter, ReportData, Verbosity, ViewOptions,
	report::{DirRecord, FileRecord, LanguageRecord, Summary},
	table::{self, Row, Table, Tone},
};
use crate::analysis::{AnalysisResults, LineCounts, LineType, stats::percentage};

pub struct HumanFormatter;

const fn line_type_label(kind: LineType) -> &'static str {
	match kind {
		LineType::Code => "Code",
		LineType::Comment => "Comment",
		LineType::Blank => "Blank",
		LineType::Shebang => "Shebang",
	}
}

fn count_cell(ctx: &FormatterContext, count: u64) -> String {
	if count == 0 { "–".to_owned() } else { ctx.number(count) }
}

fn share_cell(ctx: &FormatterContext, part: u64, total: u64) -> String {
	format!("{}%", ctx.percent(percentage(part, total)))
}

fn counts_cells(ctx: &FormatterContext, counts: LineCounts) -> [String; 4] {
	[
		count_cell(ctx, counts.code),
		count_cell(ctx, counts.comment),
		count_cell(ctx, counts.blank),
		count_cell(ctx, counts.shebang),
	]
}

impl OutputFormatter for HumanFormatter {
	fn write_output(
		&self,
		results: &AnalysisResults,
		paths: &[PathBuf],
		view_options: ViewOptions,
		writer: &mut dyn Write,
	) -> Result<()> {
		let (ctx, report) = self.prepare_report(results, paths, view_options);
		Self::write_title(&report, &ctx, writer)?;
		writeln!(writer)?;
		if view_options.verbosity == Verbosity::Summary {
			Self::write_footer(&report.summary, &ctx, None, 0, writer)?;
			return Ok(());
		}
		if view_options.by_dir {
			if report.directories.is_empty() && report.dirs_hidden.is_none() {
				writeln!(writer, "No recognized programming languages found.")?;
				return Ok(());
			}
			Self::write_dir_breakdown(&report, &ctx, writer)?;
			return Ok(());
		}
		if report.languages.is_empty() && report.languages_hidden.is_none() {
			writeln!(writer, "No recognized programming languages found.")?;
			return Ok(());
		}
		Self::write_language_breakdown(&report, &ctx, writer)?;
		Ok(())
	}
}

impl HumanFormatter {
	fn write_title(report: &ReportData, ctx: &FormatterContext, writer: &mut dyn Write) -> Result<()> {
		let summary = &report.summary;
		let line = format!(
			"{} — {} {}, {} {}, {}",
			report.title(),
			ctx.number(summary.total_files),
			crate::display::formatting::pluralize(summary.total_files, "file", "files"),
			ctx.number(summary.counts.total),
			crate::display::formatting::pluralize(summary.counts.total, "line", "lines"),
			summary.total_size_human
		);
		writeln!(writer, "{}", table::styled(&line, Tone::Bold, ctx.options.color))?;
		Ok(())
	}

	fn composition_parts(summary: &Summary, ctx: &FormatterContext) -> Vec<String> {
		[LineType::Code, LineType::Comment, LineType::Blank, LineType::Shebang]
			.into_iter()
			.filter(|&kind| summary.counts.get(kind) > 0)
			.map(|kind| format!("{} {}%", line_type_label(kind), ctx.percent(summary.counts.percentage(kind))))
			.collect()
	}

	fn write_footer(
		summary: &Summary,
		ctx: &FormatterContext,
		hidden: Option<&str>,
		table_width: usize,
		writer: &mut dyn Write,
	) -> Result<()> {
		let parts = Self::composition_parts(summary, ctx);
		let footer = parts.join(" · ");
		if footer.is_empty() && hidden.is_none() {
			return Ok(());
		}
		let indent = ctx.indent(1);
		table::write_footer(writer, &indent, &footer, hidden, table_width, ctx.options.color)
	}

	fn write_language_breakdown(report: &ReportData, ctx: &FormatterContext, writer: &mut dyn Write) -> Result<()> {
		let rows = report.languages.iter().flat_map(|language| Self::language_rows(language, &report.summary, ctx)).collect();
		let headers: Vec<String> = ["Language", "Files", "Lines", "Code", "Comment", "Blank", "Shebang", "Size", "Share"]
			.into_iter()
			.map(str::to_owned)
			.collect();
		let table = Table::new(headers, rows, Some(Self::total_row(&report.summary, ctx)));
		let indent = ctx.indent(1);
		let width = table::write_table(writer, &indent, &table, ctx.options.color)?;
		writeln!(writer)?;
		let hidden = report
			.languages_hidden
			.map(|n| format!("({} {} not shown)", n, crate::display::formatting::pluralize(n as u64, "language", "languages")));
		if !Self::composition_parts(&report.summary, ctx).is_empty() || hidden.is_some() {
			Self::write_footer(&report.summary, ctx, hidden.as_deref(), width, writer)?;
		}
		Ok(())
	}

	fn language_rows<'a>(language: &'a LanguageRecord<'a>, summary: &Summary, ctx: &FormatterContext) -> Vec<Row> {
		let counts = counts_cells(ctx, language.counts);
		let mut rows = vec![Row::new(
			language.name,
			vec![
				ctx.number(language.files),
				ctx.number(language.counts.total),
				counts[0].clone(),
				counts[1].clone(),
				counts[2].clone(),
				counts[3].clone(),
				ctx.size(language.size),
				share_cell(ctx, language.counts.total, summary.counts.total),
			],
			Tone::Normal,
		)];
		for embedded in &language.embedded {
			let embedded_counts = counts_cells(ctx, embedded.counts);
			rows.push(Row::new(
				format!("  ↳ {}", embedded.name),
				vec![
					"–".to_owned(),
					ctx.number(embedded.counts.total),
					embedded_counts[0].clone(),
					embedded_counts[1].clone(),
					embedded_counts[2].clone(),
					embedded_counts[3].clone(),
					"–".to_owned(),
					share_cell(ctx, embedded.counts.total, summary.counts.total),
				],
				Tone::Dim,
			));
		}
		if let Some(files) = &language.files_detail {
			rows.extend(Self::file_rows(files, summary, ctx));
		}
		rows
	}

	fn write_dir_breakdown(report: &ReportData, ctx: &FormatterContext, writer: &mut dyn Write) -> Result<()> {
		let rows = report.directories.iter().flat_map(|dir| Self::dir_rows(dir, &report.summary, ctx)).collect();
		let headers: Vec<String> = ["Directory", "Files", "Lines", "Code", "Comment", "Blank", "Shebang", "Size", "Share"]
			.into_iter()
			.map(str::to_owned)
			.collect();
		let table = Table::new(headers, rows, Some(Self::total_row(&report.summary, ctx)));
		let indent = ctx.indent(1);
		let width = table::write_table(writer, &indent, &table, ctx.options.color)?;
		writeln!(writer)?;
		let hidden = report
			.dirs_hidden
			.map(|n| format!("({} {} not shown)", n, crate::display::formatting::pluralize(n as u64, "directory", "directories")));
		if !Self::composition_parts(&report.summary, ctx).is_empty() || hidden.is_some() {
			Self::write_footer(&report.summary, ctx, hidden.as_deref(), width, writer)?;
		}
		Ok(())
	}

	fn dir_rows<'a>(dir: &'a DirRecord<'a>, summary: &Summary, ctx: &FormatterContext) -> Vec<Row> {
		let counts = counts_cells(ctx, dir.counts);
		let mut rows = vec![Row::new(
			dir.path,
			vec![
				ctx.number(dir.files),
				ctx.number(dir.counts.total),
				counts[0].clone(),
				counts[1].clone(),
				counts[2].clone(),
				counts[3].clone(),
				ctx.size(dir.size),
				share_cell(ctx, dir.counts.total, summary.counts.total),
			],
			Tone::Normal,
		)];
		if let Some(files) = &dir.files_detail {
			rows.extend(Self::file_rows(files, summary, ctx));
		}
		rows
	}

	fn file_rows(files: &[FileRecord], summary: &Summary, ctx: &FormatterContext) -> Vec<Row> {
		files
			.iter()
			.map(|file| {
				let counts = counts_cells(ctx, file.counts);
				Row::new(
					format!("{}{}", ctx.indent(1), file.path),
					vec![
						ctx.number(1),
						ctx.number(file.counts.total),
						counts[0].clone(),
						counts[1].clone(),
						counts[2].clone(),
						counts[3].clone(),
						ctx.size(file.size),
						share_cell(ctx, file.counts.total, summary.counts.total),
					],
					Tone::Dim,
				)
			})
			.collect()
	}

	fn total_row(summary: &Summary, ctx: &FormatterContext) -> Row {
		let counts = counts_cells(ctx, summary.counts);
		Row::new(
			"Total",
			vec![
				ctx.number(summary.total_files),
				ctx.number(summary.counts.total),
				counts[0].clone(),
				counts[1].clone(),
				counts[2].clone(),
				counts[3].clone(),
				ctx.size(summary.total_size),
				share_cell(ctx, summary.counts.total, summary.counts.total),
			],
			Tone::Bold,
		)
	}
}

#[cfg(test)]
mod tests {
	use std::path::PathBuf;

	use super::HumanFormatter;
	use crate::{
		analysis::{AnalysisResults, LineCounts},
		display::{OutputFormatter, ViewOptions, options::IndentStyle},
	};

	fn render(options: ViewOptions) -> String {
		let mut results = AnalysisResults::default();
		let rust = crate::langs::LANGUAGES.iter().find(|l| l.name == "Rust").unwrap();
		let python = crate::langs::LANGUAGES.iter().find(|l| l.name == "Python").unwrap();
		results.add_file(rust, LineCounts { total: 12, code: 10, comment: 0, blank: 2, shebang: 0 }.into(), 100, Some("src/main.rs".to_owned()));
		results.add_file(python, LineCounts { total: 4, code: 3, comment: 0, blank: 0, shebang: 1 }.into(), 40, Some("src/tool.py".to_owned()));
		let mut buf = Vec::new();
		HumanFormatter.write_output(&results, &[PathBuf::from("src")], options, &mut buf).unwrap();
		String::from_utf8(buf).unwrap()
	}

	#[test]
	fn table_has_title_headers_total_and_composition() {
		let output = render(ViewOptions::default());
		let lines: Vec<&str> = output.lines().collect();
		assert_eq!(lines[0], "src — 2 files, 16 lines, 140 B");
		assert_eq!(lines[1], "");
		assert!(lines[2].starts_with("\tLanguage") && lines[2].ends_with("Share"), "{output}");
		assert!(lines[3].starts_with("\t────"), "{output}");
		assert!(lines.iter().any(|line| line.starts_with("\tRust") && line.ends_with("75.0%")), "{output}");
		assert!(lines.iter().any(|line| line.starts_with("\tTotal") && line.contains("16") && line.ends_with("100.0%")), "{output}");
		assert!(output.contains("Code 81.2% · Blank 12.5% · Shebang 6.2%"), "{output}");
		assert!(output.ends_with("Shebang 6.2%\n"), "{output}");
	}

	#[test]
	fn zero_line_counts_use_a_dash() {
		let output = render(ViewOptions::default());
		let python = output.lines().find(|line| line.starts_with("\tPython")).unwrap();
		assert!(python.contains("  –"), "{output}");
		assert!(!python.contains(" 0 "), "{output}");
	}

	#[test]
	fn human_output_uses_configured_indent() {
		let options = ViewOptions { indent_style: IndentStyle::Spaces(4), ..Default::default() };
		let output = render(options);
		assert!(output.lines().nth(2).unwrap().starts_with("    Language"), "{output}");
	}

	#[test]
	fn color_wraps_headings_and_rules_when_enabled() {
		let options = ViewOptions { color: true, ..Default::default() };
		let output = render(options);
		assert!(output.contains("\x1b[1m"), "{output}");
		assert!(output.contains("\x1b[2m"), "{output}");
		assert!(output.contains("\x1b[0m"), "{output}");
	}
}
