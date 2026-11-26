//! Phase 6's PDF spike: prove the three things the plan asks about before
//! committing to a report layout.
//!
//! The spike builds a report the shape a KMZ export report needs — a repeated
//! header, a ruled feature table that breaks across pages, an embedded image, a
//! footer with the page number — with `printpdf`, then reads the bytes back with
//! `lopdf` and checks the structure. It is deliberately not wired into the app:
//! the point is to test the library's tables, pagination and images, not to ship
//! a half report.

use lopdf::{Document, Object};
use printpdf::*;

/// Rows that fit between the header and the space reserved for the image and
/// footer at A4 with 15 mm margins.
const ROWS_PER_PAGE: usize = 26;

/// A4 width and height in millimetres.
const PAGE_W: f32 = 210.0;
const PAGE_H: f32 = 297.0;

/// Table geometry, millimetres from the left edge.
const LEFT: f32 = 15.0;
const COL_NAME: f32 = 15.0;
const COL_TYPE: f32 = 105.0;
const COL_AREA: f32 = 135.0;
const RIGHT: f32 = 195.0;

/// Top of the table header row.
const TABLE_TOP: f32 = 264.0;
const HEADER_HEIGHT: f32 = 7.0;
const ROW_HEIGHT: f32 = 7.0;

fn text(ops: &mut Vec<Op>, x: f32, y: f32, size: f32, value: &str) {
    ops.extend_from_slice(&[
        Op::StartTextSection,
        Op::SetTextCursor {
            pos: Point::new(Mm(x), Mm(y)),
        },
        Op::SetFont {
            font: PdfFontHandle::Builtin(BuiltinFont::Helvetica),
            size: Pt(size),
        },
        Op::SetFillColor {
            col: Color::Rgb(Rgb::new(0.12, 0.12, 0.14, None)),
        },
        Op::ShowText {
            items: vec![TextItem::Text(value.to_string())],
        },
        Op::EndTextSection,
    ]);
}

fn grey_text(ops: &mut Vec<Op>, x: f32, y: f32, size: f32, value: &str) {
    ops.extend_from_slice(&[
        Op::StartTextSection,
        Op::SetTextCursor {
            pos: Point::new(Mm(x), Mm(y)),
        },
        Op::SetFont {
            font: PdfFontHandle::Builtin(BuiltinFont::Helvetica),
            size: Pt(size),
        },
        Op::SetFillColor {
            col: Color::Rgb(Rgb::new(0.45, 0.45, 0.48, None)),
        },
        Op::ShowText {
            items: vec![TextItem::Text(value.to_string())],
        },
        Op::EndTextSection,
    ]);
}

fn line(ops: &mut Vec<Op>, x1: f32, y1: f32, x2: f32, y2: f32) {
    ops.push(Op::DrawLine {
        line: Line {
            points: vec![
                LinePoint {
                    p: Point::new(Mm(x1), Mm(y1)),
                    bezier: false,
                },
                LinePoint {
                    p: Point::new(Mm(x2), Mm(y2)),
                    bezier: false,
                },
            ],
            is_closed: false,
        },
    });
}

fn fill_rect(ops: &mut Vec<Op>, x: f32, y: f32, w: f32, h: f32) {
    ops.push(Op::DrawRectangle {
        rectangle: Rect {
            x: Pt::from(Mm(x)),
            y: Pt::from(Mm(y)),
            width: Pt::from(Mm(w)),
            height: Pt::from(Mm(h)),
            mode: Some(PaintMode::Fill),
            winding_order: Some(WindingOrder::NonZero),
        },
    });
}

fn page_header(ops: &mut Vec<Op>, page: usize, pages: usize, rows: usize) {
    text(ops, LEFT, 280.0, 18.0, "GeoPoint area report");
    grey_text(
        ops,
        LEFT,
        272.0,
        9.0,
        &format!("Spike report · {rows} features · page {page} of {pages}"),
    );
}

fn table(ops: &mut Vec<Op>, first: usize, last: usize) {
    // Header band.
    ops.push(Op::SetFillColor {
        col: Color::Rgb(Rgb::new(0.94, 0.95, 0.96, None)),
    });
    fill_rect(
        ops,
        LEFT,
        TABLE_TOP - HEADER_HEIGHT,
        RIGHT - LEFT,
        HEADER_HEIGHT,
    );
    text(ops, COL_NAME + 1.0, TABLE_TOP - 5.0, 8.0, "Name");
    text(ops, COL_TYPE + 1.0, TABLE_TOP - 5.0, 8.0, "Type");
    text(ops, COL_AREA + 1.0, TABLE_TOP - 5.0, 8.0, "Area (m²)");

    ops.push(Op::SetOutlineColor {
        col: Color::Rgb(Rgb::new(0.75, 0.76, 0.78, None)),
    });
    ops.push(Op::SetOutlineThickness { pt: Pt(0.4) });

    // Rows, then the rule under each one, so the table is ruled even when the
    // last page holds a short slice.
    let mut y = TABLE_TOP - HEADER_HEIGHT;
    for i in first..last {
        let top = y;
        let baseline = top - 4.8;
        text(ops, COL_NAME + 1.0, baseline, 8.0, &format!("Feature {i}"));
        text(ops, COL_TYPE + 1.0, baseline, 8.0, "Point");
        text(
            ops,
            COL_AREA + 1.0,
            baseline,
            8.0,
            &format!("{:.2}", 1_000.0 + i as f64),
        );
        y = top - ROW_HEIGHT;
        line(ops, LEFT, y, RIGHT, y);
    }

    // Column rules span the header and every row written on this page.
    let bottom = TABLE_TOP - HEADER_HEIGHT - (last - first) as f32 * ROW_HEIGHT;
    for x in [COL_NAME, COL_TYPE, COL_AREA, RIGHT] {
        line(ops, x, TABLE_TOP, x, bottom);
    }
}

/// A gradient generated in code: the spike must prove embedding, not file
/// decoding, so no image file or codec is involved.
fn gradient() -> RawImage {
    let (w, h) = (32usize, 8usize);
    let mut pixels = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            pixels.push((x * 255 / (w - 1)) as u8);
            pixels.push((y * 255 / (h - 1)) as u8);
            pixels.push(96);
        }
    }
    RawImage {
        pixels: RawImageData::U8(pixels),
        width: w,
        height: h,
        data_format: RawImageFormat::RGB8,
        tag: Vec::new(),
    }
}

/// Build the report and return its bytes and page count.
fn report(rows: usize) -> (Vec<u8>, usize) {
    let mut doc = PdfDocument::new("GeoPoint area report (spike)");
    let image_id = doc.add_image(&gradient());

    let pages = rows.div_ceil(ROWS_PER_PAGE).max(1);
    let mut built = Vec::with_capacity(pages);
    for page in 0..pages {
        let mut ops = Vec::new();
        page_header(&mut ops, page + 1, pages, rows);
        let first = page * ROWS_PER_PAGE;
        let last = (first + ROWS_PER_PAGE).min(rows);
        table(&mut ops, first, last);

        // The embedded image sits under the table on the first page, scaled to
        // 60 x 15 mm by choosing the dpi for 32 x 8 pixels.
        if page == 0 {
            let dpi = 32.0 / (Pt::from(Mm(60.0)).0 / 72.0);
            ops.push(Op::UseXobject {
                id: image_id.clone(),
                transform: XObjectTransform {
                    dpi: Some(dpi),
                    translate_x: Some(Pt::from(Mm(LEFT))),
                    translate_y: Some(Pt::from(Mm(28.0))),
                    ..Default::default()
                },
            });
        }
        grey_text(
            &mut ops,
            LEFT,
            14.0,
            7.5,
            &format!(
                "Page {} of {} · the gradient above is an embedded RGB image",
                page + 1,
                pages
            ),
        );
        built.push(PdfPage::new(Mm(PAGE_W), Mm(PAGE_H), ops));
    }

    let bytes = doc
        .with_pages(built)
        .save(&PdfSaveOptions::default(), &mut Vec::new());
    (bytes, pages)
}

fn resolve<'a>(doc: &'a Document, object: &'a Object) -> &'a Object {
    match object {
        Object::Reference(id) => doc.get_object(*id).unwrap(),
        other => other,
    }
}

fn content(doc: &Document, page: lopdf::ObjectId) -> String {
    String::from_utf8_lossy(&doc.get_page_content(page)).into_owned()
}

#[test]
fn the_spike_has_pages_a_ruled_table_and_an_image() {
    let rows = 70;
    let (bytes, pages) = report(rows);
    assert!(bytes.starts_with(b"%PDF-"), "not a PDF");
    assert_eq!(pages, 3, "26 + 26 + 18 rows");

    let doc = Document::load_mem(&bytes).unwrap();
    let page_ids: Vec<lopdf::ObjectId> = doc.get_pages().into_values().collect();
    assert_eq!(page_ids.len(), 3);

    // Every page has a content stream with text and drawn rules.
    let first = content(&doc, page_ids[0]);
    let second = content(&doc, page_ids[1]);
    let third = content(&doc, page_ids[2]);
    // 26 + 26 + 18 rows: every page carries three cells per row and a rule
    // under each row, so the counts are what a table looks like in the stream.
    for (name, page, rows) in [
        ("first", &first, 26usize),
        ("second", &second, 26),
        ("third", &third, 18),
    ] {
        assert!(
            page.matches("Tj").count() >= rows * 3,
            "{name} page has too few text shows"
        );
        assert!(
            page.matches("S\n").count() >= rows,
            "{name} page has too few stroked rules"
        );
    }
    // Page breaks really happened: the labels move to the next page and the
    // short last page carries fewer rows than a full one.
    assert!(first.contains("Feature 0"));
    assert!(!first.contains("Feature 26"));
    assert!(second.contains("Feature 26"));
    assert!(third.contains("Feature 52"));
    assert!(third.matches("Tj").count() < first.matches("Tj").count());

    // The first page's resources hold exactly one image XObject, with the
    // dimensions and colour space the spike asked for.
    let page = doc.get_object(page_ids[0]).unwrap().as_dict().unwrap();
    let resources = resolve(&doc, page.get(b"Resources").unwrap())
        .as_dict()
        .unwrap();
    let xobjects = resolve(&doc, resources.get(b"XObject").unwrap())
        .as_dict()
        .unwrap();
    let images: Vec<&lopdf::Stream> = xobjects
        .iter()
        .filter_map(|(_, object)| resolve(&doc, object).as_stream().ok())
        .filter(|stream| {
            stream
                .dict
                .get(b"Subtype")
                .and_then(|s| s.as_name())
                .map(|n| n == b"Image")
                .unwrap_or(false)
        })
        .collect();
    assert_eq!(images.len(), 1, "one embedded image");
    let image = images[0];
    assert_eq!(image.dict.get(b"Width").unwrap().as_i64().unwrap(), 32);
    assert_eq!(image.dict.get(b"Height").unwrap().as_i64().unwrap(), 8);
    assert_eq!(
        image.dict.get(b"ColorSpace").unwrap().as_name().unwrap(),
        b"DeviceRGB"
    );

    // The image is registered on every page's resources by the writer, so the
    // proof that it was placed once is the page content: page one draws the
    // XObject, the others do not.
    assert!(first.contains("Do"), "the first page places the image");
    assert!(!second.contains("Do"), "the second page places nothing");
    assert!(!third.contains("Do"));
}

#[test]
fn an_empty_report_is_still_one_readable_page() {
    let (bytes, pages) = report(0);
    assert_eq!(pages, 1);
    let doc = Document::load_mem(&bytes).unwrap();
    assert_eq!(doc.get_pages().len(), 1);
    let page = content(&doc, *doc.get_pages().values().next().unwrap());
    assert!(page.contains("GeoPoint area report"));
}
