//! OOXML document-property scrubber. It rewrites only the three standard
//! document-property parts and preserves all other package entries unchanged.

use std::io::{Cursor, Read, Write};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

use super::ContainerError;

const CORE: &[u8] = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:dcmitype="http://purl.org/dc/dcmitype/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"/>"#;
const APP: &[u8] = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"/>"#;
const CUSTOM: &[u8] = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/custom-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"/>"#;

pub fn inspect_package(input: &[u8]) -> Result<Vec<(String, String)>, ContainerError> {
    let cursor = Cursor::new(input);
    let mut archive = ZipArchive::new(cursor).map_err(|_| ContainerError::Invalid)?;
    let mut values = Vec::new();
    for name in ["docProps/core.xml", "docProps/app.xml", "docProps/custom.xml"] {
        let Ok(mut entry) = archive.by_name(name) else { continue; };
        if entry.size() > 4 * 1024 * 1024 { return Err(ContainerError::LimitExceeded); }
        let mut xml = String::new();
        entry.read_to_string(&mut xml).map_err(|_| ContainerError::Invalid)?;
        let document = roxmltree::Document::parse(&xml).map_err(|_| ContainerError::Invalid)?;
        for node in document.descendants().filter(|node| node.is_element()) {
            let Some(value) = node.text().map(str::trim).filter(|value| !value.is_empty()) else { continue; };
            values.push((node.tag_name().name().to_string(), value.chars().take(8192).collect()));
        }
    }
    Ok(values)
}

pub fn strip(input: &[u8]) -> Result<(Vec<u8>, usize), ContainerError> {
    let cursor = Cursor::new(input);
    let mut archive = ZipArchive::new(cursor).map_err(|_| ContainerError::Invalid)?;
    let mut output = Cursor::new(Vec::with_capacity(input.len()));
    let mut writer = ZipWriter::new(&mut output);
    let options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o644);
    let mut removed = 0usize;
    let mut seen_core = false;
    let mut seen_app = false;
    let mut seen_custom = false;

    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|_| ContainerError::Invalid)?;
        let name = entry.name().to_string();
        let is_dir = entry.is_dir();
        let modified = entry.last_modified();
        let mut bytes = Vec::new();
        if entry.size() > 512 * 1024 * 1024 { return Err(ContainerError::LimitExceeded); }
        entry.read_to_end(&mut bytes).map_err(|_| ContainerError::Invalid)?;
        drop(entry);

        let replacement = match name.as_str() {
            "docProps/core.xml" => { seen_core = true; removed += 1; Some(CORE) }
            "docProps/app.xml" => { seen_app = true; removed += 1; Some(APP) }
            "docProps/custom.xml" => { seen_custom = true; removed += 1; Some(CUSTOM) }
            _ => None,
        };
        if is_dir {
            writer.add_directory(name, options).map_err(|_| ContainerError::Invalid)?;
        } else {
            let options = options.last_modified_time(modified);
            writer.start_file(name, options).map_err(|_| ContainerError::Invalid)?;
            if let Some(replacement) = replacement {
                writer.write_all(replacement).map_err(|_| ContainerError::Invalid)?;
            } else {
                writer.write_all(&bytes).map_err(|_| ContainerError::Invalid)?;
            }
        }
    }
    if removed == 0 { return Err(ContainerError::NothingToClean); }
    // Ensure canonical empty property parts exist even when absent in the source.
    for (name, present, content) in [
        ("docProps/core.xml", seen_core, CORE),
        ("docProps/app.xml", seen_app, APP),
        ("docProps/custom.xml", seen_custom, CUSTOM),
    ] {
        if !present {
            writer.start_file(name, options).map_err(|_| ContainerError::Invalid)?;
            writer.write_all(content).map_err(|_| ContainerError::Invalid)?;
        }
    }
    writer.finish().map_err(|_| ContainerError::Invalid)?;
    Ok((output.into_inner(), removed))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleans_standard_docprops_and_preserves_document_content() {
        let mut source = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut source);
            let options = SimpleFileOptions::default();
            writer.start_file("word/document.xml", options).unwrap();
            writer.write_all(b"<w:document>ORIGINAL BODY</w:document>").unwrap();
            writer.start_file("docProps/core.xml", options).unwrap();
            writer.write_all(b"<cp:coreProperties xmlns:dc=\"urn:dc\"><dc:creator>Private Author</dc:creator><dc:title>Private Title</dc:title></cp:coreProperties>").unwrap();
            writer.finish().unwrap();
        }
        let (cleaned, removed) = strip(source.get_ref()).unwrap();
        assert_eq!(removed, 1);
        let mut archive = ZipArchive::new(Cursor::new(cleaned)).unwrap();
        let mut body = String::new();
        archive.by_name("word/document.xml").unwrap().read_to_string(&mut body).unwrap();
        assert!(body.contains("ORIGINAL BODY"));
        let mut properties = String::new();
        archive.by_name("docProps/core.xml").unwrap().read_to_string(&mut properties).unwrap();
        assert!(!properties.contains("Private Author"));
        assert!(!properties.contains("Private Title"));
    }
    #[test]
    fn rejects_non_zip_files() {
        assert_eq!(strip(b"not a document").unwrap_err(), ContainerError::Invalid);
    }
}
