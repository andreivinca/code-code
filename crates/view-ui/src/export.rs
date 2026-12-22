//! A view's grid written out as a file.

use code_code_core::plugin::export::ExportFormat;
use code_code_core::plugin::view::View;

/// The grid of `view` written in `format`, and a name for its file: its title, without
/// `extension`, that of the documents its project runs. `None` when it shows no grid.
pub fn exported(view: &View, format: ExportFormat, extension: Option<&str>) -> Option<(String, String)> {
    Some((format.write(view.grid()?), format!("{}.{}", file_stem(&view.title, extension), format.extension())))
}

/// `title` as a file name, without `extension`, that of the documents the project runs:
/// the characters file systems refuse made `_`.
fn file_stem(title: &str, extension: Option<&str>) -> String {
    let refused = |c: char| r#"<>:"/\|?*"#.contains(c) || c.is_control();
    let suffix = extension.map(|extension| format!(".{extension}"));
    let title = suffix.as_deref().and_then(|suffix| title.strip_suffix(suffix)).unwrap_or(title);
    let stem = title.replace(refused, "_");
    match stem.trim().is_empty() {
        true => "results".to_string(),
        false => stem.trim().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use code_code_core::plugin::view::{Cell, Grid, GridColumn, GridRow, ViewBody};

    use super::*;

    /// A view titled `title` that shows `body`.
    fn view(title: &str, body: ViewBody) -> View {
        View { key: String::new(), title: title.into(), body, status: String::new(), error: None }
    }

    #[test]
    fn a_grid_s_file_is_named_after_its_title() {
        let grid = Grid { columns: vec![GridColumn::new("id", "int")], rows: vec![GridRow::new(vec![Cell::text("7")])], ..Grid::default() };
        let named = |title: &str| exported(&view(title, ViewBody::Grid(grid.clone())), ExportFormat::Csv, Some("sql"));
        assert_eq!(named("Query 1.sql"), Some(("id\r\n7\r\n".into(), "Query 1.csv".into())));
        assert_eq!(named("dbo.orders · a/b").unwrap().1, "dbo.orders · a_b.csv");
        assert_eq!(named(" ").unwrap().1, "results.csv");
        assert_eq!(exported(&view("Messages", ViewBody::Text("Done".into())), ExportFormat::Csv, None), None);
    }
}
