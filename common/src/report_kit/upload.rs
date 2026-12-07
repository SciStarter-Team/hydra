//! Reading the spreadsheets staff upload to a report: a CSV file, pasted
//! text, or an Excel or OpenDocument workbook, and finding the email
//! addresses written in them. **Shared file**; see `report_kit.rs`.

use std::io::Cursor;

use calamine::{Reader, open_workbook_auto_from_rs};

/// One sheet of an upload. A CSV file or pasted text is a single sheet,
/// named by the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sheet {
    pub name: String,
    /// Every row, each cell trimmed.
    pub rows: Vec<Vec<String>>,
}

/// The first bytes of a workbook: a zip archive (xlsx, ods) or an OLE
/// compound document (xls). Anything else is read as CSV.
const WORKBOOK_SIGNATURES: &[&[u8]] = &[b"PK\x03\x04", b"\xD0\xCF\x11\xE0"];

/// The sheets of an upload named `filename`, which is only used in the
/// message for staff if it cannot be read. A workbook is told from CSV by
/// its content, not its name.
pub fn read_sheets(filename: &str, bytes: &[u8]) -> Result<Vec<Sheet>, String> {
    if WORKBOOK_SIGNATURES
        .iter()
        .any(|signature| bytes.starts_with(signature))
    {
        read_workbook(filename, bytes)
    } else {
        read_csv(filename, bytes).map(|sheet| vec![sheet])
    }
}

fn read_workbook(filename: &str, bytes: &[u8]) -> Result<Vec<Sheet>, String> {
    let mut workbook = open_workbook_auto_from_rs(Cursor::new(bytes))
        .map_err(|err| format!("{filename} could not be read as a spreadsheet ({err})."))?;

    Ok(workbook
        .worksheets()
        .into_iter()
        .map(|(name, range)| Sheet {
            name,
            rows: range
                .rows()
                .map(|row| {
                    row.iter()
                        .map(|cell| cell.to_string().trim().to_owned())
                        .collect()
                })
                .collect(),
        })
        .collect())
}

fn read_csv(filename: &str, bytes: &[u8]) -> Result<Sheet, String> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);

    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(bytes);

    let mut rows: Vec<Vec<String>> = Vec::new();

    for record in reader.records() {
        let record =
            record.map_err(|err| format!("{filename} could not be read as a CSV file ({err})."))?;
        rows.push(record.iter().map(|cell| cell.trim().to_owned()).collect());
    }

    Ok(Sheet {
        name: filename.to_owned(),
        rows,
    })
}

/// The email addresses written anywhere in a cell, as whole words.
pub fn addresses_in(cell: &str) -> Vec<String> {
    cell.split(|c: char| c.is_whitespace() || ",;:<>()[]\"'".contains(c))
        .map(|word| word.trim_end_matches('.'))
        .filter(|word| word.contains('@'))
        .filter(|word| word.parse::<lettre::Address>().is_ok())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-sheet workbook holding `cells`, written as Excel would write
    /// it: shared strings, and rows of cells referring to them.
    fn xlsx(sheet: &str, cells: &[&[&str]]) -> Vec<u8> {
        use std::io::Write;
        use zip::write::SimpleFileOptions;

        let strings: Vec<&str> = cells.iter().flat_map(|row| row.iter().copied()).collect();
        let shared: String = strings
            .iter()
            .map(|s| format!("<si><t>{s}</t></si>"))
            .collect();

        let mut index = 0;
        let mut rows = String::new();
        for (r, row) in cells.iter().enumerate() {
            rows.push_str(&format!(r#"<row r="{}">"#, r + 1));
            for (c, _) in row.iter().enumerate() {
                let column = (b'A' + c as u8) as char;
                rows.push_str(&format!(
                    r#"<c r="{column}{}" t="s"><v>{index}</v></c>"#,
                    r + 1
                ));
                index += 1;
            }
            rows.push_str("</row>");
        }

        let files = [
            (
                "[Content_Types].xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/></Types>"#.to_owned(),
            ),
            (
                "_rels/.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_owned(),
            ),
            (
                "xl/workbook.xml",
                format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="{sheet}" sheetId="1" r:id="rId1"/></sheets></workbook>"#
                ),
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#.to_owned(),
            ),
            (
                "xl/sharedStrings.xml",
                format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?><sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="{n}" uniqueCount="{n}">{shared}</sst>"#,
                    n = strings.len()
                ),
            ),
            (
                "xl/worksheets/sheet1.xml",
                format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{rows}</sheetData></worksheet>"#
                ),
            ),
        ];

        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in files {
            zip.start_file(
                name,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn a_csv_file_is_one_sheet_of_trimmed_cells() {
        let sheets = read_sheets(
            "roster.csv",
            b"\xEF\xBB\xBFName, Email\nAda , ada@example.invalid\n",
        )
        .unwrap();

        assert_eq!(
            sheets,
            vec![Sheet {
                name: String::from("roster.csv"),
                rows: vec![
                    vec![String::from("Name"), String::from("Email")],
                    vec![String::from("Ada"), String::from("ada@example.invalid")],
                ],
            }]
        );
    }

    #[test]
    fn a_workbook_is_read_by_its_content_whatever_its_name() {
        let bytes = xlsx(
            "Ambassadors",
            &[&["Name", "Email"], &["Ada", " ada@example.invalid "]],
        );
        let sheets = read_sheets("roster.csv", &bytes).unwrap();

        assert_eq!(sheets.len(), 1);
        assert_eq!(sheets[0].name, "Ambassadors");
        assert_eq!(sheets[0].rows[1], vec!["Ada", "ada@example.invalid"]);
    }

    #[test]
    fn a_broken_workbook_is_refused_by_name() {
        let problem = read_sheets("roster.xlsx", b"PK\x03\x04 not really").unwrap_err();

        assert!(problem.starts_with("roster.xlsx could not be read as a spreadsheet"));
    }

    #[test]
    fn only_whole_addresses_are_taken_from_a_cell() {
        assert_eq!(
            addresses_in("mailto:ada@example.invalid"),
            vec!["ada@example.invalid"]
        );
        assert!(addresses_in("@scistarter on social media").is_empty());
        assert!(addresses_in("a@b@c").is_empty());
        assert_eq!(
            addresses_in(r#""Ada L" <ada@example.invalid>; grace@example.invalid."#),
            vec!["ada@example.invalid", "grace@example.invalid"]
        );
    }
}
