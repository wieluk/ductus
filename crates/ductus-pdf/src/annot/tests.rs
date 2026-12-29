use super::*;
use crate::PdfFile;
use crate::testpdf::make_pdf;
use ductus_core::{Document as Page, Item, ItemRef, Png};
use tiny_skia::Pixmap;

fn write_all(
    pdf: &[u8],
    ink: &[PageInk],
    objects: &[PlacedObject],
    lines: &[ReadLine],
    text_layer: &[u8],
) -> Result<Vec<u8>, Error> {
    let additions = Additions {
        ink,
        objects,
        lines,
        text_layer,
        bookmarks: &[],
    };
    write_annotations(pdf, &additions)
}

fn write_ink(pdf: &[u8], ink: &[PageInk]) -> Vec<u8> {
    write_all(pdf, ink, &[], &[], &[]).unwrap()
}

fn read(pdf: &[u8]) -> Saved {
    read_saved(pdf.to_vec()).unwrap().0
}

fn stroke(points: &[(f64, f64)], tool: Tool, tilt: bool) -> Stroke {
    Stroke {
        id: StrokeId(0),
        style: StrokeStyle {
            tool,
            color: if tool == Tool::Pen {
                Rgba::rgb(0.1, 0.2, 0.9)
            } else {
                Rgba {
                    r: 1.0,
                    g: 0.85,
                    b: 0.1,
                    a: 0.4,
                }
            },
            width: if tool == Tool::Pen { 4.0 } else { 18.0 },
            ..StrokeStyle::default()
        },
        points: points
            .iter()
            .enumerate()
            .map(|(i, &(x, y))| InkPoint {
                x,
                y,
                pressure: 0.8,
                tilt_x: if tilt { 0.5 } else { 0.0 },
                tilt_y: 0.0,
                t: i as u32 * 10,
            })
            .collect(),
    }
}

fn sample_ink(page: usize) -> Vec<PageInk> {
    let line: Vec<_> = (0..=20)
        .map(|i| (100.0 + f64::from(i) * 10.0, 400.0))
        .collect();
    vec![
        PageInk {
            page,
            order: 0,
            stroke: stroke(&line, Tool::Pen, true),
            at: "20261229094500,83200".parse().ok(),
        },
        PageInk {
            page,
            order: 0,
            stroke: stroke(&[(100.0, 450.0), (300.0, 450.0)], Tool::Highlighter, false),
            at: None,
        },
    ]
}

fn ductus_annotation_count(bytes: &[u8]) -> (usize, usize) {
    let doc = Document::load_mem(bytes).unwrap();
    let (mut ours, mut foreign) = (0, 0);
    for (_, page) in doc.get_pages() {
        for e in page_annotations(&doc, page) {
            if is_ours(&e) { ours += 1 } else { foreign += 1 }
        }
    }
    (ours, foreign)
}

/// Render tests are skipped without pdfium (set DUCTUS_PDFIUM).
fn pdfium_or_skip() -> bool {
    match engine() {
        Ok(_) => true,
        Err(e) => {
            assert!(
                std::env::var_os("DUCTUS_PDFIUM").is_none(),
                "DUCTUS_PDFIUM set but {e}"
            );
            eprintln!("skipping rendering check: {e}");
            false
        }
    }
}

fn render(bytes: &[u8], page: usize) -> Pixmap {
    let file = PdfFile::open(bytes.to_vec()).unwrap();
    let (w, h) = file.page_sizes()[page];
    let mut pixmap = Pixmap::new(w.ceil() as u32, h.ceil() as u32).unwrap();
    file.render_into(page, &mut pixmap, (0.0, 0.0), 1.0)
        .unwrap();
    if let Ok(dir) = std::env::var("DUCTUS_SHOTS") {
        std::fs::create_dir_all(&dir).unwrap();
        let name = format!("{dir}/pdf-{}-{page}.png", bytes.len());
        pixmap.save_png(name).unwrap();
    }
    pixmap
}

fn rgb(p: &Pixmap, x: u32, y: u32) -> (u8, u8, u8) {
    let c = p.pixel(x, y).unwrap().demultiply();
    (c.red(), c.green(), c.blue())
}

#[test]
fn ink_round_trips_through_the_pdf() {
    let original = make_pdf(&[(595.0, 842.0, 0), (595.0, 842.0, 0)]);
    let written = write_ink(&original, &sample_ink(1));
    let back = read(&written).ink;
    assert_eq!(back.len(), 2);
    assert!(back.iter().all(|i| i.page == 1));
    let pen = back
        .iter()
        .find(|i| i.stroke.style.tool == Tool::Pen)
        .unwrap();
    assert_eq!(pen.stroke.points.len(), 21);
    assert!((pen.stroke.points[5].x - 150.0).abs() < 0.01);
    assert_eq!(pen.stroke.points[5].tilt_x, 0.5);
    assert_eq!(pen.at, sample_ink(1)[0].at);
    assert!(pen.at.is_some());
    assert!((pen.stroke.style.color.b - 0.9).abs() < 0.01);
    let marker = back
        .iter()
        .find(|i| i.stroke.style.tool == Tool::Highlighter)
        .unwrap();
    assert!((marker.stroke.style.color.a - 0.4).abs() < 0.01);
}

#[test]
fn the_original_bytes_stay_intact() {
    let original = make_pdf(&[(595.0, 842.0, 0)]);
    let written = write_ink(&original, &sample_ink(0));
    assert!(written.starts_with(&original), "incremental update appends");
}

#[test]
fn repeated_saves_replace_our_update() {
    let original = make_pdf(&[(595.0, 842.0, 0)]);
    let first = write_ink(&original, &sample_ink(0));
    let mut more = sample_ink(0);
    more.extend(sample_ink(0));
    let second = write_ink(&first, &more);
    let third = write_ink(&second, &sample_ink(0));
    assert!(second.starts_with(&original) && third.starts_with(&original));
    assert_eq!(
        third.len(),
        first.len(),
        "back to one update of the same size"
    );
    assert_eq!(ductus_annotation_count(&second).0, 4);
    assert_eq!(ductus_annotation_count(&third).0, 2);
    assert!(write_ink(&third, &[]).len() < first.len());
}

fn foreign_update(bytes: &[u8]) -> Vec<u8> {
    let mut pdf = Update::of(Document::load_mem(bytes).unwrap());
    let page = page_ids(&pdf.prev)[0];
    let note = pdf.new.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Text",
        "Rect" => vec![10.into(), 10.into(), 30.into(), 30.into()],
        "Contents" => Object::string_literal("from another app"),
    });
    let annots = page_annotations(&pdf.prev, page);
    let mut annots: Vec<Object> = annots.into_iter().map(|a| a.0.clone()).collect();
    annots.push(note.into());
    pdf.dictionary(page).unwrap().set("Annots", annots);
    pdf.save(bytes).unwrap()
}

#[test]
fn updates_by_other_programs_are_kept() {
    let original = make_pdf(&[(595.0, 842.0, 0)]);
    let ours = write_ink(&original, &sample_ink(0));
    let theirs = foreign_update(&ours);
    let again = write_ink(&theirs, &sample_ink(0));
    assert!(
        again.starts_with(&theirs),
        "their update is part of the new base"
    );
    assert_eq!(ductus_annotation_count(&again), (2, 1));
}

#[test]
fn stripping_keeps_foreign_annotations() {
    let original = make_pdf(&[(595.0, 842.0, 0)]);
    let theirs = foreign_update(&write_ink(&original, &sample_ink(0)));
    let stripped = read_saved(theirs).unwrap().1;
    assert_eq!(ductus_annotation_count(&stripped), (0, 1));
}

#[test]
fn rotated_pages_map_ink_to_the_displayed_position() {
    if !pdfium_or_skip() {
        return;
    }
    for rotate in [90, 180, 270] {
        let pdf = make_pdf(&[(595.0, 842.0, rotate)]);
        let written = write_ink(&pdf, &sample_ink(0));
        let page = render(&written, 0);
        let (r, _, b) = rgb(&page, 200, 400);
        assert!(
            b > 150 && r < 100,
            "rotate {rotate}: ink expected at (200, 400)"
        );
    }
}

#[test]
fn an_export_draws_ink_into_the_page() {
    if !pdfium_or_skip() {
        return;
    }
    let pdf = make_pdf(&[(595.0, 842.0, 0)]);
    let flat = crate::flatten(write_ink(&pdf, &sample_ink(0))).unwrap();
    assert_eq!(ductus_annotation_count(&flat).0, 0, "no annotations left");
    let (r, g, b) = rgb(&render(&flat, 0), 200, 400);
    assert!(r > 240 && g > 240 && b > 240, "drawn once, from the note");
    let ink = sample_ink(0).into_iter().map(|i| i.stroke);
    let doc = Page::with_contents(Default::default(), ink);
    let area = [kurbo::Rect::new(0.0, 0.0, 595.0 / 0.75, 842.0 / 0.75)];
    let full = crate::add_layers(&flat, &doc, &area, &|_| None, &[]).unwrap();
    let (r, _, b) = rgb(&render(&full, 0), 200, 400);
    assert!(b > 150 && r < 100, "ink is part of the page content");
}

/// A red picture, some black text on it and blue ink, all at (60, 60) to (180, 180).
fn pile() -> ([Item; 3], Png) {
    use ductus_core::{Image, TextBox};
    let mut red = Pixmap::new(4, 4).unwrap();
    red.fill(tiny_skia::Color::from_rgba8(220, 20, 20, 255));
    let (id, x, y, width, height) = (StrokeId(0), 60.0, 60.0, 120.0, 120.0);
    let picture = Image {
        id,
        source: "img.png".into(),
        x,
        y,
        width,
        height,
        angle: 0.0,
    };
    let text = TextBox {
        id,
        markdown: "MMMM ".repeat(20),
        x,
        y,
        width,
        height,
        angle: 0.0,
        scale: 1.0,
    };
    let ink = stroke(&[(70.0, 120.0), (170.0, 120.0)], Tool::Pen, false);
    (
        [picture.into(), text.into(), ink.into()],
        red.encode_png().unwrap().into(),
    )
}

/// What of the pile shows: text, ink.
fn shows(page: &Pixmap) -> (bool, bool) {
    let any =
        |f: fn((u8, u8, u8)) -> bool| (62..178).any(|x| (62..178).any(|y| f(rgb(page, x, y))));
    (
        any(|(r, g, b)| r < 60 && g < 60 && b < 60),
        any(|(r, _, b)| b > 150 && r < 100),
    )
}

#[test]
fn an_export_stacks_things_as_on_screen() {
    if !pdfium_or_skip() {
        return;
    }
    let ([picture, text, ink], red) = pile();
    let image = |_: &str| crate::PdfImage::from_png(&red);
    let area = [kurbo::Rect::new(0.0, 0.0, 595.0 / 0.75, 842.0 / 0.75)];
    let base = blank_pdf(595.0, 842.0);
    // Laid out by the app, one page per run of text.
    let laid_out = |doc: &Page| {
        let runs = crate::text_pages_of_export(doc, &area).len();
        let page = write_all(&base, &[], &[placed(text.clone(), &red)], &[], &[]).unwrap();
        crate::merge(&vec![page; runs]).unwrap()
    };
    let shown = |items: &[&Item]| {
        let items = items.iter().map(|&i| i.clone());
        let doc = Page::with_items(Default::default(), items);
        let out = crate::add_layers(&base, &doc, &area, &image, &laid_out(&doc)).unwrap();
        shows(&render(&out, 0))
    };
    assert_eq!(shown(&[&picture, &text, &ink]), (true, true));
    assert_eq!(shown(&[&text, &ink, &picture]), (false, false));
    assert_eq!(shown(&[&text, &picture, &ink]), (false, true));
    assert_eq!(shown(&[&ink, &picture, &text]), (true, false));
    // Text below and above the picture is laid out separately.
    assert_eq!(shown(&[&text, &picture, &text]), (true, false));
}

fn placed(item: Item, png: &Png) -> PlacedObject {
    PlacedObject {
        page: 0,
        order: 0,
        png: match &item {
            Item::Image(_) => png.clone(),
            _ => Default::default(),
        },
        item,
        at: None,
    }
}

#[test]
fn a_pdf_written_on_keeps_the_stacking_order() {
    let ([picture, text, ink], red) = pile();
    let sizes = [(800.0, 1000.0)];
    let kinds = |doc: &Page| {
        let items = doc.items().into_iter().map(|i| match i {
            ItemRef::Stroke(_) => 'i',
            ItemRef::Image(_) => 'p',
            _ => 't',
        });
        items.collect::<String>()
    };
    let base = make_pdf(&[(600.0, 750.0, 0)]);
    for order in [
        [&picture, &text, &ink],
        [&text, &ink, &picture],
        [&ink, &picture, &text],
    ] {
        let items = order.map(Clone::clone);
        let mut doc = Page::with_items(Default::default(), items);
        doc.set_pdf_sheets(sizes.to_vec());
        let objects = crate::objects_by_page(&doc, &|_| Some(red.clone()));
        let ink = crate::ink_by_page(&doc);
        let saved = write_all(&base, &ink, &objects, &[], &[]).unwrap();
        let back = read(&saved);
        let items = crate::document_items(&sizes, back.ink, back.objects);
        let again = Page::with_timed_items(Default::default(), items);
        assert_eq!(kinds(&again), kinds(&doc));
        if pdfium_or_skip() {
            // Other readers show ink on top, but the rest as it is stacked.
            let text_on_top = kinds(&doc).find('t') > kinds(&doc).find('p');
            assert_eq!(shows(&render(&saved, 0)), (text_on_top, true));
        }
    }
}

#[test]
fn laid_out_text_lands_where_it_is_shown_on_rotated_pages() {
    if !pdfium_or_skip() {
        return;
    }
    let ([_, text, _], _) = pile();
    for rotate in [90, 180] {
        let base = make_pdf(&[(595.0, 842.0, rotate)]);
        let shown = if rotate == 90 {
            (842.0, 595.0)
        } else {
            (595.0, 842.0)
        };
        let overlay = make_pdf(&[(shown.0, shown.1, 0)]);
        let doc = Page::with_items(Default::default(), [text.clone()]);
        let area = [kurbo::Rect::new(0.0, 0.0, shown.0 / 0.75, shown.1 / 0.75)];
        let merged = crate::add_layers(&base, &doc, &area, &|_| None, &overlay).unwrap();
        let page = render(&merged, 0);
        let (r, g, b) = rgb(&page, 80, 80);
        assert!(
            r > 200 && g < 60 && b < 60,
            "rotate {rotate}: overlay square at (80, 80)"
        );
    }
}

fn blank_pdf(width: f64, height: f64) -> Vec<u8> {
    crate::compose(&[], &[crate::SheetSource::Blank { width, height }]).unwrap()
}

#[test]
fn turned_objects_come_back_and_show_turned() {
    if !pdfium_or_skip() {
        return;
    }
    use ductus_core::{Image, MathBox, TextBox};
    let mut red = Pixmap::new(4, 4).unwrap();
    red.fill(tiny_skia::Color::from_rgba8(220, 20, 20, 255));
    let red = Png::from(red.encode_png().unwrap());
    let id = StrokeId(0);
    let picture = Image {
        id,
        source: "img.png".into(),
        x: 100.0,
        y: 300.0,
        width: 200.0,
        height: 40.0,
        angle: 90.0,
    };
    let text = TextBox {
        id,
        markdown: "MMMMMMMMMMMM".into(),
        x: 400.0,
        y: 300.0,
        width: 200.0,
        height: 20.0,
        angle: 90.0,
        scale: 1.0,
    };
    let mut math = MathBox {
        id,
        source: r"\frac{a+b+c+d+e}{1}".into(),
        syntax: "latex".into(),
        x: 60.0,
        y: 700.0,
        width: 0.0,
        height: 0.0,
        angle: -90.0,
        scale: 3.0,
        color: Rgba::rgb(0.1, 0.2, 0.9),
    };
    (math.width, math.height) = ductus_math::size(&math).unwrap();
    let items: [Item; 3] = [picture.into(), text.into(), math.into()];
    let shows = |page: &Pixmap, area: kurbo::Rect, f: fn((u8, u8, u8)) -> bool| {
        let area = area.inset(-2.0);
        let mut pixels = (area.x0 as u32..area.x1 as u32)
            .flat_map(|x| (area.y0 as u32..area.y1 as u32).map(move |y| (x, y)));
        pixels.any(|(x, y)| f(rgb(page, x, y)))
    };
    let red_ink = |(r, g, b): (u8, u8, u8)| r > 180 && g < 80 && b < 80;
    let dark = |(r, g, b): (u8, u8, u8)| r < 120 && g < 120 && b < 120;
    let blue = |(r, _, b): (u8, u8, u8)| b > 150 && r < 120;
    // The upper quarter of what they cover now, which was empty before the turn.
    let upper = |item: &Item| {
        let r = ductus_ink::item_rect(item.as_ref());
        kurbo::Rect::new(r.x0, r.y0, r.x1, r.y0 + r.height() / 4.0)
    };
    // Pages turned by their viewer as well.
    for turn in [0, 90] {
        let pdf = make_pdf(&[(800.0, 900.0, turn)]);
        let objects = items.clone().map(|item| PlacedObject {
            page: 0,
            order: 0,
            png: match &item {
                Item::Image(_) => red.clone(),
                _ => Default::default(),
            },
            item,
            at: None,
        });
        let saved = write_all(&pdf, &[], &objects, &[], &[]).unwrap();
        let angle = |o: &PlacedObject| o.item.as_ref().placement().map(|(_, angle)| angle);
        let back = read_saved(saved.clone()).unwrap().0.objects;
        assert_eq!(back[..2], objects[..2]);
        assert_eq!(angle(&back[2]), Some(-90.0));
        let page = render(&saved, 0);
        assert!(shows(&page, upper(&items[0]), red_ink), "picture, {turn}");
        assert!(!shows(
            &page,
            kurbo::Rect::new(100.0, 300.0, 170.0, 340.0),
            red_ink
        ));
        assert!(shows(&page, upper(&items[1]), dark), "text, {turn}");
        assert!(shows(&page, upper(&items[2]), blue), "formula, {turn}");
    }
    let doc = Page::with_items(Default::default(), items.clone());
    let image = |_: &str| crate::PdfImage::from_png(&red);
    let areas = crate::page_areas(&doc);
    let area = areas[0];
    let base = crate::paper_pages(&doc).unwrap();
    let page = render(
        &crate::add_layers(&base, &doc, &areas, &image, &[]).unwrap(),
        0,
    );
    let on_page = |item: &Item| upper(item) - area.origin().to_vec2();
    assert!(shows(&page, on_page(&items[0]), red_ink));
    assert!(shows(&page, on_page(&items[2]), blue));
}

#[test]
fn other_readers_show_text_formulas_and_pictures() {
    if !pdfium_or_skip() {
        return;
    }
    use ductus_core::{Image, MathBox, TextBox};
    let mut red = Pixmap::new(4, 4).unwrap();
    red.fill(tiny_skia::Color::from_rgba8(220, 20, 20, 255));
    let mut math = MathBox {
        id: StrokeId(0),
        source: r"\int_0^1 x\,dx".into(),
        syntax: "latex".into(),
        x: 60.0,
        y: 500.0,
        width: 0.0,
        height: 0.0,
        angle: 0.0,
        scale: 3.0,
        color: Rgba::rgb(0.1, 0.2, 0.9),
    };
    (math.width, math.height) = ductus_math::size(&math).unwrap();
    let objects = [
        Item::Image(Image {
            id: StrokeId(0),
            source: "img.png".into(),
            x: 60.0,
            y: 60.0,
            width: 120.0,
            height: 120.0,
            angle: 0.0,
        }),
        Item::Text(TextBox {
            id: StrokeId(0),
            markdown: "**Hello** readers".into(),
            x: 60.0,
            y: 300.0,
            width: 400.0,
            height: 50.0,
            angle: 0.0,
            scale: 1.0,
        }),
        Item::Math(math),
    ]
    .map(|item| PlacedObject {
        page: 0,
        order: 0,
        png: match &item {
            Item::Image(_) => red.encode_png().unwrap().into(),
            _ => Default::default(),
        },
        item,
        at: None,
    });
    let pdf = make_pdf(&[(595.0, 842.0, 0)]);
    // Rendered at one pixel per document unit.
    let page = render(&write_all(&pdf, &[], &objects, &[], &[]).unwrap(), 0);
    let count = |x0: u32, y0: u32, w: u32, h: u32, f: &dyn Fn((u8, u8, u8)) -> bool| {
        (x0..x0 + w)
            .flat_map(|x| (y0..y0 + h).map(move |y| (x, y)))
            .filter(|&(x, y)| f(rgb(&page, x, y)))
            .count()
    };
    let (r, g, _) = rgb(&page, 120, 120);
    assert!(r > 200 && g < 60, "the picture");
    let dark = |(r, g, b): (u8, u8, u8)| r < 100 && g < 100 && b < 100;
    assert!(count(60, 300, 300, 50, &dark) > 30, "the text");
    let blue = |(r, _, b): (u8, u8, u8)| b > 150 && r < 100;
    assert!(count(60, 500, 200, 120, &blue) > 30, "the formula");
}

#[test]
fn text_read_from_ink_stays_with_its_page() {
    let pdf = make_pdf(&[(300.0, 400.0, 0), (300.0, 400.0, 0)]);
    let line = ReadLine {
        page: 1,
        rect: (10.5, 20.0, 100.25, 30.0),
        points: 42,
        text: "Grenzwert \u{3b5} (für) x".into(),
        lang: Some("de".into()),
        ink: vec![0, 0x1f, u64::MAX],
    };
    assert_eq!(read(&pdf).lines, []);
    let lines = std::slice::from_ref(&line);
    let ink = sample_ink(1);
    let saved = write_all(&pdf, &ink, &[], lines, &[]).unwrap();
    assert_eq!(read(&saved).lines, [line]);
    let cleared = write_all(&saved, &ink, &[], &[], &[]).unwrap();
    assert_eq!(read(&cleared).lines, []);
}

#[test]
fn a_highlight_over_text_is_a_standard_one() {
    let pdf = make_pdf(&[(600.0, 750.0, 0)]);
    let ink = |points: &[(f64, f64)]| PageInk {
        page: 0,
        order: 0,
        stroke: stroke(points, Tool::Highlighter, false),
        at: None,
    };
    let line = ink(&[(106.3, 100.0), (293.7, 100.0)]);
    let by_hand = ink(&[(100.0, 200.0), (200.0, 204.0), (300.0, 200.0)]);
    let saved = write_ink(&pdf, &[line.clone(), by_hand.clone()]);
    let doc = Document::load_mem(&saved).unwrap();
    let annots = page_annotations(&doc, page_ids(&doc)[0]);
    let kinds: Vec<_> = annots
        .iter()
        .map(|a| text_at(a.1.unwrap(), b"Subtype").unwrap())
        .collect();
    assert_eq!(kinds, ["Highlight", "Ink"]);
    let quad = annots[0].1.unwrap().get(b"QuadPoints").unwrap();
    let quad: Vec<f64> = quad.as_array().unwrap().iter().filter_map(number).collect();
    // From (100, 91) to (300, 109) in units of 3/4 point, y up.
    let expected = [75.0, 681.75, 225.0, 681.75, 75.0, 668.25, 225.0, 668.25];
    let near = quad.iter().zip(expected).all(|(a, b)| (a - b).abs() < 0.01);
    assert!(near && quad.len() == 8, "{quad:?}");
    // It stays ink for Ductus.
    let back = read(&saved).ink;
    assert_eq!(back[0].stroke, line.stroke);
    assert_eq!(back[1].stroke, by_hand.stroke);
}
