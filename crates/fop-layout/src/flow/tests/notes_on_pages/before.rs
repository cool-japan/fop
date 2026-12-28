//! Before-floats

use super::*;

/// A before-float with a block for each of these lines
fn float(lines: &[&str]) -> String {
    let lines: String = lines.iter().map(|line| block(line)).collect();
    format!(r#"<fo:float float="before">{lines}</fo:float>"#)
}

fn lines(names: &[&str]) -> String {
    names.iter().map(|name| block(name)).collect()
}

/// The float is above all text of its page, and the separator between them.
#[test]
fn a_before_float_is_at_the_top_of_its_page() {
    let content = format!(
        "{}{}",
        block("a"),
        block(&format!("b{}", float(&["F", "G"])))
    );
    let line = separator("before-float", &block("="));
    assert_eq!(
        every_page(&quiet(&with((120, 96), &line, &content))),
        [[
            at("F", 10.0, 10.0),
            at("G", 10.0, 22.0),
            at("a", 10.0, 46.0),
            at("b", 10.0, 58.0),
            at("=", 10.0, 34.0)
        ]]
    );
}

/// The page has room for four lines. With the float "d" would have to go. The next page takes
/// it, also if that begins with a forced break, or if nothing else is left.
#[test]
fn a_before_float_that_does_not_fit_is_on_the_next_page() {
    let text = format!(
        "{}{}",
        lines(&["a", "b", "c"]),
        block(&format!("d{}", float(&["F", "G"])))
    );
    let first = ["a", "b", "c", "d"].iter().zip([10.0, 22.0, 34.0, 46.0]);
    let first: Vec<_> = first.map(|(name, top)| at(name, 10.0, top)).collect();
    let above = [at("F", 10.0, 10.0), at("G", 10.0, 22.0)];
    let with_e = [&above[..], &[at("e", 10.0, 34.0)]].concat();
    for (after, second) in [
        (block("e"), with_e.clone()),
        (
            r#"<fo:block break-before="page">e</fo:block>"#.into(),
            with_e,
        ),
        (String::new(), above.to_vec()),
    ] {
        let pages = quiet(&flow((120, 48), &format!("{text}{after}")));
        assert_eq!(every_page(&pages), [first.clone(), second], "{after}");
    }
}

/// A float is not in front of one that is anchored before it, also if only the second one has
/// room on the page.
#[test]
fn before_floats_stay_in_order() {
    let content = format!(
        "{}{}{}",
        lines(&["a", "b"]),
        block(&format!("c{}{}", float(&["F", "G"]), float(&["H"]))),
        lines(&["d", "e"])
    );
    // 36 + 24 and 36 + 36 are more than 48pt.
    assert_eq!(
        every_page(&quiet(&flow((120, 48), &content))),
        [
            vec![
                at("a", 10.0, 10.0),
                at("b", 10.0, 22.0),
                at("c", 10.0, 34.0),
                at("d", 10.0, 46.0)
            ],
            vec![
                at("F", 10.0, 10.0),
                at("G", 10.0, 22.0),
                at("H", 10.0, 34.0),
                at("e", 10.0, 46.0)
            ]
        ]
    );
}

/// Eight lines on pages of five: the float fills one page, and no text is below the rest of it
/// until it has ended.
#[test]
fn a_before_float_that_is_higher_than_a_page() {
    let names = ["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8"];
    let content = format!("{}{}", block(&format!("a{}", float(&names))), block("b"));
    let pages = quiet(&flow((120, 60), &content));
    let pages = every_page(&pages);
    let texts =
        |page: usize| -> Vec<&str> { pages[page].iter().map(|line| line.0.as_str()).collect() };
    let all: Vec<&str> = (0..pages.len()).flat_map(texts).collect();
    // The text that cites it is not held back.
    let found: Vec<_> = all
        .iter()
        .filter(|text| text.starts_with('F'))
        .copied()
        .collect();
    assert_eq!(found, names);
    assert_eq!(texts(0), ["a", "b"]);
    assert_eq!(texts(1), names[..5]);
    assert_eq!(texts(2), names[5..]);
    assert_eq!(pages.len(), 3);
}

/// From the top: the float, the text at the end of the room for it, and the note.
#[test]
fn a_before_float_and_a_footnote_on_one_page() {
    let content = block(&format!("a{}{}", float(&["F"]), note("*", &["N"])));
    let regions = r#"<fo:region-body display-align="after"/>"#;
    let statics = separator("before-float", &block("=")) + &separator("footnote", &block("-"));
    let tree = document((120, 96), regions, &sequence("", &statics, &content));
    assert_eq!(
        starts(&quiet(&tree), 0),
        [
            at("F", 10.0, 10.0),
            at("a*", 10.0, 70.0),
            at("N", 10.0, 94.0),
            at("=", 10.0, 22.0),
            at("-", 10.0, 82.0)
        ]
    );
}

/// The space between two floats, and the one between the last float and the separator, whose
/// border is no space: 6pt and 4pt.
#[test]
fn spaces_around_before_floats() {
    let one = float(&["F"]).replace("<fo:block>", r#"<fo:block space-after="6pt">"#);
    let two = float(&["G"]).replace(
        "<fo:block>",
        r#"<fo:block space-before="2pt" space-after="1pt">"#,
    );
    let line = r#"<fo:block space-before="4pt" space-before.conditionality="retain" border-top="1pt solid black">=</fo:block>"#;
    let content = block(&format!("a{one}{two}"));
    let tree = with((120, 96), &separator("before-float", line), &content);
    assert_eq!(
        starts(&quiet(&tree), 0),
        [
            at("F", 10.0, 10.0),
            at("G", 10.0, 28.0),
            at("a", 10.0, 57.0),
            at("=", 10.0, 45.0)
        ]
    );
}

/// Ids in a float, that of the float itself, citations, links and markers count where the
/// float is, not where it is anchored.
#[test]
fn references_in_before_floats() {
    let head = before(r#"<fo:block><fo:retrieve-marker retrieve-class-name="m"/></fo:block>"#);
    let float = r#"<fo:float float="before" id="f"><fo:block id="b" start-indent="6pt"><fo:marker marker-class-name="m">mark</fo:marker><fo:basic-link internal-destination="z">to</fo:basic-link> <fo:page-number-citation ref-id="z"/></fo:block></fo:float>"#;
    let content = format!(
        r#"<fo:block>a</fo:block><fo:block>b</fo:block><fo:block>c</fo:block><fo:block>d{float}</fo:block><fo:block id="z">z <fo:page-number-citation ref-id="b"/></fo:block>"#
    );
    let tree = document((120, 96), REGIONS, &sequence("", &head, &content));
    let pages = quiet(&tree);
    assert_eq!(pages.id("b"), (2, 16.0, 34.0));
    // Its own area is as wide as the body.
    assert_eq!(pages.id("f"), (2, 10.0, 34.0));
    // The page of the citation does not have the marker yet.
    assert_eq!(pages.texts(0), ["a", "b", "c", "d"]);
    assert_eq!(
        starts(&pages, 1),
        [
            at("mark", 10.0, 10.0),
            at("to 2", 16.0, 34.0),
            at("z 2", 10.0, 46.0)
        ]
    );
    assert_eq!(links(&pages, "z"), [[16_000, 12_000]]);
}

/// A float in the cell of an automatic table, which is laid out more than once, and in a
/// container of a list
#[test]
fn before_floats_of_other_objects() {
    let content = format!(
        r#"<fo:table><fo:table-body><fo:table-row><fo:table-cell><fo:block>1{}</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table><fo:list-block><fo:list-item><fo:list-item-label><fo:block/></fo:list-item-label><fo:list-item-body><fo:block-container height="12pt"><fo:block>2{}</fo:block></fo:block-container></fo:list-item-body></fo:list-item></fo:list-block>"#,
        float(&["F"]),
        float(&["G"])
    );
    assert_eq!(
        starts(&quiet(&flow((120, 96), &content)), 0),
        [
            at("F", 10.0, 10.0),
            at("G", 10.0, 22.0),
            at("1", 10.0, 34.0),
            at("2", 10.0, 46.0)
        ]
    );
}

/// 6.12.2: static content has no place for before-floats. They stand where they are, like
/// `float="none"`, and an event tells so.
#[test]
fn before_floats_where_there_are_none() {
    let head = before(&block(&format!("h{}", float(&["F"]))));
    let tree = document((120, 96), REGIONS, &sequence("", &head, &block("x")));
    let (pages, found) = events(&tree);
    assert_eq!(found, [event("layout.misplaced-note", "float")]);
    assert_eq!(
        starts(&pages, 0),
        [
            at("h", 10.0, 10.0),
            at("F", 10.0, 22.0),
            at("x", 10.0, 34.0)
        ]
    );
}

/// In a turned body the floats are at the before-edge, which is on the left, and the notes on
/// the right. The lines are 60pt long there.
#[test]
fn a_turned_body_with_a_before_float_and_a_footnote() {
    let float = float(&["F"]).replace("<fo:block>", r#"<fo:block id="f">"#);
    let note = note("*", &["N"]).replace("<fo:block>", r#"<fo:block id="n">"#);
    let content = format!(r#"<fo:block id="a">a{float}{note}</fo:block>"#);
    let regions = r#"<fo:region-body reference-orientation="90"/>"#;
    let tree = document((96, 60), regions, &sequence("", "", &content));
    let pages = quiet(&tree);
    assert_eq!(pages.id("f"), (1, 10.0, 10.0));
    assert_eq!(pages.id("a"), (1, 22.0, 10.0));
    assert_eq!(pages.id("n"), (1, 94.0, 10.0));
}
