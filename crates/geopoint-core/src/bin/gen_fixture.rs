//! Generate a synthetic KMZ for scaling tests.
//!
//! Usage: gen_fixture <output.kmz> <feature-count>
//!
//! The shape mirrors real exports: nested folders, a shared style, a schema,
//! ExtendedData per feature, a polygon with holes and a few resources.

use std::env;
use std::fs::File;
use std::io::Write;

use zip::write::SimpleFileOptions;

const ICON: &[u8] = b"\x89PNG\r\n\x1a\nsynthetic-icon";

fn main() -> std::io::Result<()> {
    let args: Vec<String> = env::args().collect();
    if args.len() != 3 {
        eprintln!("usage: gen_fixture <output.kmz> <feature-count>");
        std::process::exit(2);
    }
    let out = &args[1];
    let count: usize = args[2].parse().expect("feature count must be a number");

    let file = File::create(out)?;
    let mut zw = zip::ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    zw.start_file("doc.kml", opts)?;

    let mut buf = String::with_capacity(128 * 1024);
    buf.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    buf.push_str("<kml xmlns=\"http://www.opengis.net/kml/2.2\" xmlns:gx=\"http://www.google.com/kml/ext/2.2\">\n");
    buf.push_str("<Document>\n<name>Generated</name>\n");
    buf.push_str("<Schema id=\"s\" name=\"Feature\"><SimpleField name=\"owner\" type=\"string\"/></Schema>\n");
    buf.push_str("<Style id=\"st\"><IconStyle><Icon><href>files/icon.png</href></Icon></IconStyle></Style>\n");

    let mut open_block: Option<usize> = None;
    let mut open_sub: Option<usize> = None;

    for i in 0..count {
        let block = i / 1000;
        let sub = (i % 1000) / 100;

        if open_block != Some(block) {
            if open_sub.is_some() {
                buf.push_str("</Folder>\n");
                open_sub = None;
            }
            if open_block.is_some() {
                buf.push_str("</Folder>\n");
            }
            buf.push_str(&format!("<Folder><name>Block {block}</name>\n"));
            open_block = Some(block);
        }
        if open_sub != Some(sub) {
            if open_sub.is_some() {
                buf.push_str("</Folder>\n");
            }
            buf.push_str(&format!("<Folder><name>Sub {sub}</name>\n"));
            open_sub = Some(sub);
        }

        let lon = -1.5 + (i % 1000) as f64 * 0.0001;
        let lat = 53.4 + (i / 1000) as f64 * 0.0001;
        let (x0, y0) = (lon, lat);
        let (x1, y1) = (lon + 0.00002, lat + 0.00002);
        let outer =
            format!("{x0:.6},{y0:.6},0 {x1:.6},{y0:.6},0 {x1:.6},{y1:.6},0 {x0:.6},{y0:.6},0");
        let (hx, hy) = (lon + 0.00001, lat + 0.00001);
        let (jx, jy) = (lon + 0.000015, lat + 0.000015);
        let inner =
            format!("{hx:.6},{hy:.6},0 {jx:.6},{hy:.6},0 {jx:.6},{jy:.6},0 {hx:.6},{hy:.6},0");
        let owner = i % 20;

        buf.push_str(&format!(
            "<Placemark id=\"p{i}\"><name>Feature {i}</name>\
<description><![CDATA[<b>Feature {i}</b> <img src=\"files/icon.png\"/>]]></description>\
<styleUrl>#st</styleUrl>\
<ExtendedData><SchemaData schemaUrl=\"#s\"><SimpleData name=\"owner\">Owner {owner}</SimpleData></SchemaData></ExtendedData>\
<Polygon><outerBoundaryIs><LinearRing><coordinates>{outer}</coordinates></LinearRing></outerBoundaryIs>\
<innerBoundaryIs><LinearRing><coordinates>{inner}</coordinates></LinearRing></innerBoundaryIs>\
</Polygon></Placemark>\n"
        ));

        if buf.len() > 96 * 1024 {
            zw.write_all(buf.as_bytes())?;
            buf.clear();
        }
    }

    if open_sub.is_some() {
        buf.push_str("</Folder>\n");
    }
    if open_block.is_some() {
        buf.push_str("</Folder>\n");
    }
    buf.push_str("</Document>\n</kml>\n");
    zw.write_all(buf.as_bytes())?;

    zw.start_file("files/icon.png", SimpleFileOptions::default())?;
    zw.write_all(ICON)?;

    zw.finish()?;
    println!("wrote {out} with {count} features");
    Ok(())
}
