use super::*;

fn counted(content: &str) -> Result<(u64, u64), String> {
    let source = format!(r#"<svg xmlns="http://www.w3.org/2000/svg">{content}</svg>"#);
    let document = Document::parse(&source).expect("test: XML");
    let mut spent = 0;
    check(&document, 50, &mut spent).map(|height| (spent, height))
}

fn cost(content: &str) -> Result<u64, String> {
    counted(content).map(|(cost, _)| cost)
}

fn is_too_large(content: &str) {
    let error = cost(content).expect_err("test: too many");
    assert!(error.contains("300000 elements"), "{error}");
}

#[test]
fn references_count_each_time() {
    assert_eq!(cost("<rect/><g><rect/></g>"), Ok(4));
    // svg, g, 2 rect; then use with g and 2 rect again
    assert_eq!(
        cost(r##"<g id="a"><rect/><rect/></g><use href="#a"/>"##),
        Ok(8)
    );
    // svg, pattern, rect, g, 2 rect; each rect shows the pattern with its rect
    let pattern = r#"<pattern id="p"><rect/></pattern>"#;
    assert_eq!(
        cost(&format!(r#"{pattern}<g fill="url(#p)"><rect/><rect/></g>"#)),
        Ok(6 + 2 * 2)
    );
    // The rule is for one of the shapes. svg, style, pattern, rect, g and 2 rect
    let rule = r#"rect.a { /* ; */ stroke: url( '#p' ) }"#;
    assert_eq!(
        cost(&format!(
            r#"<style>{rule}</style>{pattern}<g><rect class="a"/><rect/></g>"#
        )),
        Ok(7 + 2)
    );
    // "M0 0L1 1L2 2" has at most 7 corners, but only one end.
    let marker = r#"<marker id="m"><rect/></marker><path d="M0 0L1 1L2 2""#;
    assert_eq!(
        cost(&format!(r#"{marker} marker-mid="url(#m)"/>"#)),
        Ok(4 + 7 * 2)
    );
    assert_eq!(
        cost(&format!(r#"{marker} marker-end="url(#m)"/>"#)),
        Ok(4 + 2)
    );
}

/// Each of these shows 1000 elements 1000 times, in a way that is easy to overlook.
#[test]
fn references_cannot_hide() {
    let many = "<rect/>".repeat(1000);
    let pattern = format!(r#"<pattern id="p">{many}</pattern>"#);
    let each = |one: &str| format!("{pattern}{}", one.repeat(1000));
    for content in [
        each(r#"<rect style="/**/fill:url(#p)"/>"#),
        each(r#"<rect style="fill/*;*/:/*a*/url('#p')"/>"#),
        // The reference to the shapes is the last one.
        format!(r##"{pattern}<g id="g">{many}</g><use fill="url(#p)" href="#g"/>"##),
        format!("<style>g rect{{fill:url(#p)}}</style>{pattern}<g>{many}</g>"),
        format!(
            r#"<mask id="p">{many}</mask><g mask="url(#p)">{}</g>"#,
            r#"<rect mask="inherit"/>"#.repeat(1000)
        ),
        // The last element with an id counts for paints.
        format!(r#"<pattern id="p"/>{pattern}<g fill="url(#p)">{many}</g>"#),
        // Each letter is a line.
        format!(
            r#"{pattern}<text fill="url(#p)" x="{}">a</text>"#,
            "1 ".repeat(1000)
        ),
        // 100 corners with 10 shapes each, which have the pattern
        format!(
            r#"{pattern}<marker id="m">{}</marker><path fill="url(#p)" marker-mid="url(#m)" d="{}"/>"#,
            r#"<rect fill="context-fill"/>"#.repeat(10),
            "L1 1".repeat(100)
        ),
    ] {
        is_too_large(&content);
    }
}

/// Each pattern shows the one before it ten times, and only the style sheet tells that.
#[test]
fn rules_make_chains() {
    let levels = 1..9;
    let rules: String = levels
        .clone()
        .map(|n| format!(".c{n}{{fill:url(#p{})}}", n - 1))
        .collect();
    let patterns: String = levels
        .map(|n| {
            let shape = format!(r#"<rect class="c{n}"/>"#);
            format!(r#"<pattern id="p{n}">{}</pattern>"#, shape.repeat(10))
        })
        .collect();
    is_too_large(&format!(
        r#"<style>{rules}</style><pattern id="p0"><rect/></pattern>{patterns}<rect fill="url(#p8)"/>"#
    ));
}

/// The first pattern shows the second one 1000 times, which shows the first one once. Where
/// the count begins must not matter.
#[test]
fn circles_are_not_cheaper() {
    let shapes = |count, target: &str| format!(r#"<rect fill="url(#{target})"/>"#).repeat(count);
    let content = format!(
        r#"{}<pattern id="a">{}</pattern><pattern id="b">{}{}</pattern>{}"#,
        shapes(1, "b"),
        shapes(1000, "b"),
        shapes(1, "a"),
        "<rect/>".repeat(1000),
        shapes(1, "a"),
    );
    is_too_large(&content);
    // Small ones are no harm.
    let small = format!(
        r##"<pattern id="a">{}</pattern><g id="b"><use href="#b"/></g>{}"##,
        shapes(1, "a"),
        shapes(1, "a")
    );
    assert!(cost(&small).is_ok());
    let many: String = (0..100)
        .map(|n| {
            format!(
                r#"<pattern id="p{n}">{}</pattern>"#,
                shapes(1, &format!("p{n}"))
            )
        })
        .collect();
    assert!(cost(&many).is_err());
}

#[test]
fn bombs_are_found_at_once() {
    let mut uses = r#"<rect id="l0"/>"#.to_string();
    for level in 1..15 {
        let one = format!(r##"<use href="#l{}"/>"##, level - 1);
        uses += &format!(r#"<g id="l{level}">{}</g>"#, one.repeat(3));
    }
    is_too_large(&uses);
    // A circle ends.
    assert!(cost(r##"<g id="a"><use href="#b"/></g><g id="b"><use href="#a"/></g>"##).is_ok());
    let deep = "<g>".repeat(51) + &"</g>".repeat(51);
    assert_eq!(cost(&deep), Err(TOO_DEEP.to_string()));
    let rules = "<style>".to_string() + &"g rect{x:1}".repeat(10_000) + "</style>";
    let error = cost(&(rules + &"<rect/>".repeat(9000))).expect_err("test: too many");
    assert!(error.contains("style sheet"), "{error}");
}

/// Each clip has the one before it, so the last one is as deep as there are clips. The
/// first ones are counted before anything refers to them.
#[test]
fn chains_are_deep_from_both_ends() {
    let chain = |length: usize| -> String {
        let clips = (1..length).map(|n| {
            let before = n - 1;
            format!(r#"<clipPath id="c{n}" clip-path="url(#c{before})"/>"#)
        });
        r#"<clipPath id="c0"/>"#.to_string() + &clips.collect::<String>()
    };
    assert_eq!(counted(&chain(40)).map(|(_, height)| height), Ok(40));
    assert_eq!(cost(&chain(60)), Err(TOO_DEEP.to_string()));
}

#[test]
fn attributes_are_counted_before_they_are_read() {
    let tag = |count: usize| {
        let attributes: String = (0..count).map(|n| format!(" a{n}='>'")).collect();
        format!("<g{attributes}/>")
    };
    assert_eq!(check_tags(&tag(20_000)), Ok(()));
    assert!(check_tags(&tag(40_000)).is_err());
    assert!(check_tags(&tag(20_000).repeat(3)).is_err());
    assert_eq!(check_tags(&tag(20).repeat(20_000)), Ok(()));
    let entity = |count| format!("<!DOCTYPE g [<!ENTITY e \"{}\">]><g/>", tag(count));
    assert_eq!(check_tags(&entity(1000)), Ok(()));
    assert!(check_tags(&entity(3000)).is_err());
}

/// The reader needs time for the square of these lengths.
#[test]
fn long_texts_and_styles_are_refused() {
    let letters = "a".repeat(100_000);
    is_too_large(&format!("<text>{letters}</text>"));
    is_too_large(&format!(r#"<rect style="{}"/>"#, "x:1;".repeat(60_000)));
    // The same letters are no trouble in lines of their own.
    let line = format!(r#"<text y="9">{}</text>"#, &letters[..100]);
    assert!(cost(&line.repeat(1000)).is_ok_and(|cost| cost < 10_000));
    // A letter goes through the points of its path.
    let on_path = |points: usize| {
        format!(
            r##"<path id="p" d="{}"/><text><textPath href="#p">{}</textPath></text>"##,
            "L1 1".repeat(points),
            &letters[..10_000]
        )
    };
    assert!(cost(&on_path(100)).is_ok());
    is_too_large(&on_path(50_000));
}

/// Each kind of rule that is left out is said once, whatever else is in the style sheets.
#[test]
fn rules_that_are_left_out_are_said() {
    let found = |styles: &str| {
        let source = format!("<svg>{styles}<rect width=\"1\" height=\"1\"/></svg>");
        super::ignored(&Document::parse(&source).expect("test: XML"), false)
    };
    let media = "the rules in @media in an SVG image are left out, whatever medium they are for";
    let fonts = "the fonts of @font-face in an SVG image are not loaded; those of the job are used";
    let print = "@media print{rect{fill:red}}";
    assert_eq!(found("<style>rect{fill:red}</style>"), [""; 0]);
    assert_eq!(
        found(&format!("<style>{print}</style><style>{print}</style>")),
        [media]
    );
    assert_eq!(
        found(&format!("<style>{print}@font-face{{}}</style>")),
        [fonts, media]
    );
}
