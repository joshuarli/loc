use std::{
	fmt::Write as _,
	io::Write,
};

use anyhow::Result;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tone {
	Normal,
	Bold,
	Dim,
}

pub(super) struct Row {
	pub label: String,
	pub cells: Vec<String>,
	pub tone: Tone,
}

impl Row {
	pub(super) fn new(label: impl Into<String>, cells: Vec<String>, tone: Tone) -> Self {
		Self { label: label.into(), cells, tone }
	}
}

pub(super) struct Table {
	pub headers: Vec<String>,
	pub rows: Vec<Row>,
	pub total: Option<Row>,
}

impl Table {
	pub const fn new(headers: Vec<String>, rows: Vec<Row>, total: Option<Row>) -> Self {
		Self { headers, rows, total }
	}
}

pub(super) fn styled(text: &str, tone: Tone, color: bool) -> String {
	if !color {
		return text.to_owned();
	}
	let code = match tone {
		Tone::Normal => return text.to_owned(),
		Tone::Bold => "\x1b[1m",
		Tone::Dim => "\x1b[2m",
	};
	format!("{code}{text}\x1b[0m")
}

fn display_width(text: &str) -> usize {
	text.chars().count()
}

fn pad_right(text: &str, width: usize) -> String {
	let padding = width.saturating_sub(display_width(text));
	format!("{text}{}", " ".repeat(padding))
}

fn pad_left(text: &str, width: usize) -> String {
	let padding = width.saturating_sub(display_width(text));
	format!("{}{text}", " ".repeat(padding))
}

fn format_row(indent: &str, label_width: usize, widths: &[usize], row: &Row) -> String {
	let mut line = format!("{indent}{}", pad_right(&row.label, label_width));
	for (cell, &width) in row.cells.iter().zip(widths) {
		let _ = write!(line, "  {}", pad_left(cell, width));
	}
	line
}

fn write_rule(writer: &mut dyn Write, indent: &str, width: usize, color: bool) -> Result<()> {
	let line = format!("{indent}{}", "─".repeat(width.saturating_sub(display_width(indent))));
	writeln!(writer, "{}", styled(&line, Tone::Dim, color))?;
	Ok(())
}

/// Write a table and return its total width in characters.
pub(super) fn write_table(writer: &mut dyn Write, indent: &str, table: &Table, color: bool) -> Result<usize> {
	let mut label_width = display_width(&table.headers[0]);
	for row in table.rows.iter().chain(table.total.iter()) {
		label_width = label_width.max(display_width(&row.label));
	}
	let columns = table.headers.len().saturating_sub(1);
	let mut widths = vec![0usize; columns];
	for (index, header) in table.headers.iter().skip(1).enumerate() {
		widths[index] = display_width(header);
	}
	for row in table.rows.iter().chain(table.total.iter()) {
		for (index, cell) in row.cells.iter().enumerate().take(columns) {
			widths[index] = widths[index].max(display_width(cell));
		}
	}
	let table_width = display_width(indent) + label_width + widths.iter().map(|width| width + 2).sum::<usize>();
	let header = Row::new(table.headers[0].clone(), table.headers[1..].to_vec(), Tone::Bold);
	let line = format_row(indent, label_width, &widths, &header);
	writeln!(writer, "{}", styled(&line, Tone::Bold, color))?;
	write_rule(writer, indent, table_width, color)?;
	for row in &table.rows {
		let line = format_row(indent, label_width, &widths, row);
		writeln!(writer, "{}", styled(&line, row.tone, color))?;
	}
	if let Some(total) = &table.total {
		write_rule(writer, indent, table_width, color)?;
		let line = format_row(indent, label_width, &widths, total);
		writeln!(writer, "{}", styled(&line, Tone::Bold, color))?;
	}
	Ok(table_width)
}

/// Write the composition footer, aligning the hidden note to the table's right edge.
pub(super) fn write_footer(
	writer: &mut dyn Write,
	indent: &str,
	footer: &str,
	hidden: Option<&str>,
	table_width: usize,
	color: bool,
) -> Result<()> {
	let line = format!("{indent}{footer}");
	if let Some(note) = hidden {
		let used = display_width(&line) + display_width(note);
		let gap = table_width.saturating_sub(used).max(2);
		writeln!(writer, "{line}{}{}", " ".repeat(gap), styled(note, Tone::Dim, color))?;
	} else if !footer.is_empty() {
		writeln!(writer, "{line}")?;
	}
	Ok(())
}
