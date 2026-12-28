//! Random documents of blocks, containers, floats, tables and lists in each other, with all
//! properties that move them: every word and every id is on a page once, and what a forced
//! break divides is on different pages
//!
//! Where things are is not looked at; [`random`](super::random) does that for simpler ones.
//! Every word is `w` and a number of its own.

use super::super::references::{alternating, events, sequence};
use super::super::support::Rng;
use std::collections::BTreeSet;
use std::fmt::Write;

struct Content {
    rng: Rng,
    fo: String,
    words: usize,
    ids: usize,
}

impl Content {
    /// A document, and the numbers of the words that a forced break is in front of
    fn random(seed: u64) -> (Self, Vec<usize>) {
        let mut content = Self {
            rng: Rng(seed * 0x9E37_79B9 + 3),
            fo: String::new(),
            words: 0,
            ids: 0,
        };
        let mut breaks = Vec::new();
        let mut is_first = true;
        while content.words < 60 {
            let (begin, first) = (content.fo.len(), content.words);
            content.any_block(0);
            let tag = content.fo[begin..].split('>').next();
            let tag = tag.expect("test: a tag");
            // Breaks have no effect on what is not in the flow, nor in front of the first block
            // that is in it.
            if tag.contains("absolute-position") {
                continue;
            }
            if tag.contains("break-before") && !is_first {
                breaks.push(first);
            }
            is_first = false;
            if tag.contains("break-after") {
                breaks.push(content.words);
            }
        }
        (content, breaks)
    }

    fn write(&mut self, text: &str) {
        self.fo.push_str(text);
    }

    fn one_of(&mut self, values: &[&'static str]) -> &'static str {
        values[self.rng.below(values.len() as u64) as usize]
    }

    /// Sometimes, once in `times`, one of the values
    fn seldom(&mut self, times: u64, values: &[&'static str]) {
        let value = self.one_of(values);
        if self.rng.one_in(times) {
            self.write(value);
        }
    }

    /// Begins an object with an id
    fn begin(&mut self, name: &str) {
        write!(self.fo, r#"<fo:{name} id="i{}""#, self.ids).expect("test: written");
        self.ids += 1;
    }

    fn text(&mut self, most: u64) {
        for _ in 0..=self.rng.below(most) {
            write!(self.fo, " w{:04}", self.words).expect("test: written");
            self.words += 1;
        }
        self.write(" ");
    }

    fn indents(&mut self, start: u64, end: u64) {
        write!(self.fo, r#" start-indent="{start}pt" end-indent="{end}pt""#)
            .expect("test: written");
    }

    /// Properties that all blocks have
    fn properties(&mut self) {
        self.seldom(
            4,
            &[
                r#" intrusion-displace="line""#,
                r#" intrusion-displace="indent""#,
                r#" intrusion-displace="block""#,
                r#" intrusion-displace="none""#,
            ],
        );
        self.seldom(
            5,
            &[r#" clear="both""#, r#" clear="start""#, r#" clear="right""#],
        );
        self.seldom(
            8,
            &[
                r#" break-before="page""#,
                r#" break-before="column""#,
                r#" break-before="even-page""#,
                r#" break-before="odd-page""#,
            ],
        );
        self.seldom(
            8,
            &[
                r#" break-after="page""#,
                r#" break-after="column""#,
                r#" break-after="even-page""#,
            ],
        );
        self.seldom(
            6,
            &[
                r#" keep-with-next.within-page="always""#,
                r#" keep-with-previous.within-page="always""#,
                r#" keep-together.within-page="always""#,
                r#" keep-together.within-page="5""#,
            ],
        );
        self.seldom(
            3,
            &[
                r#" space-before="4pt" space-after="13pt""#,
                r#" space-before="9pt""#,
            ],
        );
        self.seldom(
            5,
            &[
                r#" padding="3pt" border="1pt solid black""#,
                r#" padding="2pt" padding-before.conditionality="retain" padding-after.conditionality="retain""#,
            ],
        );
        self.seldom(6, &[r#" widows="1""#, r#" orphans="3""#]);
    }

    fn block(&mut self, depth: u32) {
        self.begin("block");
        self.properties();
        let (start, end) = (self.rng.below(3) * 5, self.rng.below(3) * 5);
        self.indents(start, end);
        self.write(">");
        for _ in 0..=self.rng.below(4) {
            self.inline(depth);
        }
        self.write("</fo:block>");
    }

    fn inline(&mut self, depth: u32) {
        match self.rng.below(12) {
            0 | 1 => self.float(depth),
            2 if depth < 4 => self.any_block(depth + 1),
            3 if depth < 3 => {
                self.begin("inline-container");
                self.seldom(
                    2,
                    &[
                        r#" reference-orientation="90""#,
                        r#" width="60pt""#,
                        r#" height="20pt""#,
                        r#" writing-mode="rl-tb""#,
                    ],
                );
                self.write(">");
                self.block(3);
                self.write("</fo:inline-container>");
            }
            4 => {
                self.begin("inline");
                self.write(r#" padding="1pt" border="1pt solid red">"#);
                self.text(5);
                self.float(depth);
                self.text(3);
                self.write("</fo:inline>");
            }
            5 => {}
            _ => self.text(14),
        }
    }

    fn any_block(&mut self, depth: u32) {
        match self.rng.below(9) {
            0 | 1 => self.container(depth),
            2 => self.table(depth),
            3 => self.list(depth),
            _ => self.block(depth),
        }
    }

    fn float(&mut self, depth: u32) {
        self.begin("float");
        let side = self.one_of(&["start", "end", "left", "right", "inside", "outside", "none"]);
        let clear = self.one_of(&["none", "none", "both", "start", "end", "inside", "outside"]);
        write!(self.fo, r#" float="{side}" clear="{clear}">"#).expect("test: written");
        for _ in 0..=self.rng.below(3) {
            if depth < 3 && self.rng.one_in(5) {
                self.any_block(3);
                continue;
            }
            self.begin("block");
            self.indents(0, 0);
            self.seldom(2, &[r#" space-before="5pt""#]);
            self.write(">");
            self.text(2);
            self.write("</fo:block>");
        }
        self.write("</fo:float>");
    }

    fn container(&mut self, depth: u32) {
        self.begin("block-container");
        self.properties();
        self.seldom(3, &[r#" width="80pt""#, r#" width="60%""#]);
        self.seldom(
            4,
            &[
                r#" height="50pt""#,
                r#" height="40%""#,
                r#" min-height="40pt""#,
                r#" max-height="70pt""#,
            ],
        );
        self.seldom(
            4,
            &[
                r#" reference-orientation="90""#,
                r#" reference-orientation="180""#,
                r#" reference-orientation="270""#,
            ],
        );
        self.seldom(
            4,
            &[
                r#" absolute-position="absolute""#,
                r#" absolute-position="absolute" top="5pt" bottom="7pt""#,
                r#" absolute-position="fixed" left="1pt" top="9pt""#,
            ],
        );
        self.seldom(
            5,
            &[
                r#" overflow="hidden""#,
                r#" display-align="center""#,
                r#" writing-mode="rl-tb""#,
            ],
        );
        self.indents(4, 0);
        self.write(">");
        for _ in 0..=self.rng.below(3) {
            self.any_block(depth + 1);
            if depth > 4 {
                break;
            }
        }
        self.write("</fo:block-container>");
    }

    fn table(&mut self, depth: u32) {
        self.begin("table");
        self.properties();
        self.seldom(2, &[r#" width="150pt""#, r#" width="100%""#]);
        self.indents(0, 0);
        self.write("><fo:table-body>");
        for _ in 0..=self.rng.below(3) {
            self.write("<fo:table-row>");
            for _ in 0..2 {
                self.begin("table-cell");
                self.write(">");
                self.inside(depth);
                self.write("</fo:table-cell>");
            }
            self.write("</fo:table-row>");
        }
        self.write("</fo:table-body></fo:table>");
    }

    fn list(&mut self, depth: u32) {
        self.begin("list-block");
        self.properties();
        self.write(
            r#" provisional-distance-between-starts="42pt" provisional-label-separation="6pt""#,
        );
        self.indents(0, 0);
        self.write(">");
        for _ in 0..=self.rng.below(2) {
            self.begin("list-item");
            self.properties();
            self.write(r#"><fo:list-item-label end-indent="label-end()"><fo:block>"#);
            self.text(1);
            self.write(
                r#"</fo:block></fo:list-item-label><fo:list-item-body start-indent="body-start()">"#,
            );
            self.inside(depth);
            self.write("</fo:list-item-body></fo:list-item>");
        }
        self.write("</fo:list-block>");
    }

    /// What is in a cell or in the body of a list
    fn inside(&mut self, depth: u32) {
        if depth < 3 {
            self.any_block(depth + 1);
        }
        self.block(4);
    }
}

/// Lays a document out on pages of two sizes in turn.
fn check(content: &Content, breaks: &[usize], sizes: [(u32, u32); 2], name: &str) {
    let tree = alternating(sizes, "<fo:region-body/>", &sequence("", "", &content.fo));
    let (pages, _) = events(&tree);
    // The page of every word. One that is too long for its line can be divided, so that the
    // letters of all are read behind each other.
    let mut page_of = vec![None; content.words];
    let mut letters = 0;
    for page in 0..pages.pages.len() {
        for text in pages.texts(page) {
            letters += text.matches('w').count();
            for word in text.split_whitespace() {
                let number = word.strip_prefix('w').filter(|number| number.len() == 4);
                if let Some(number) = number.and_then(|number| number.parse::<usize>().ok()) {
                    page_of[number] = Some(page);
                }
            }
        }
    }
    assert_eq!(letters, content.words, "words of {name}");
    let ids: BTreeSet<String> = pages.ids().into_iter().map(|id| id.0).collect();
    let lost: Vec<_> = (0..content.ids)
        .map(|id| format!("i{id}"))
        .filter(|id| !ids.contains(id))
        .collect();
    assert!(lost.is_empty(), "{lost:?} of {name}");
    for &at in breaks {
        let last = page_of[..at].iter().flatten().max();
        let first = page_of[at..].iter().flatten().min();
        if let (Some(last), Some(first)) = (last, first) {
            assert!(last < first, "break in front of w{at:04} of {name}");
        }
    }
}

const SIZES: [[(u32, u32); 2]; 4] = [
    [(200, 300), (200, 300)],
    [(200, 110), (200, 110)],
    [(200, 120), (160, 90)],
    [(150, 60), (210, 200)],
];

#[test]
fn random_documents_keep_words_ids_and_breaks() {
    let mut all_breaks = 0;
    for seed in 1..=30 {
        let (content, breaks) = Content::random(seed);
        all_breaks += breaks.len();
        for sizes in SIZES {
            check(&content, &breaks, sizes, &format!("{seed} {sizes:?}"));
        }
    }
    assert!(all_breaks > 0);
}

/// Shortened from longer random documents in which a float or an id has been lost or a break
/// has not been made
#[test]
fn small_documents_keep_words_ids_and_breaks() {
    let block =
        |properties: &str, content: &str| format!("<fo:block {properties}>{content}</fo:block>");
    let float = |words: &str| {
        let blocks: String = words.split(' ').map(|word| block("", word)).collect();
        format!(r#"<fo:float float="left">{blocks}</fo:float>"#)
    };
    let (page, even) = (r#"break-after="page""#, r#"break-after="even-page""#);
    let i0 = r#"id="i0""#;
    let tall = float("w0001 w0002 w0003 w0004 w0005 w0006 w0007");
    let cases = [
        // The words, the ids, the words behind breaks
        (
            block("", "w0000")
                + &block(page, &(block("", "w0001") + &block(i0, &float("w0002"))))
                + &block("", "w0003"),
            4,
            1,
            vec![3],
        ),
        (
            block("", "w0000")
                + &block(&format!("{i0} {even}"), &float("w0001"))
                + &block("", "w0002"),
            3,
            1,
            vec![2],
        ),
        (
            block("", "w0000") + &block(r#"id="i0" break-before="page""#, &float("w0001")),
            2,
            1,
            vec![1],
        ),
        (
            block("", "w0000")
                + "<fo:block/>"
                + &block(&format!("{i0} {even}"), &tall)
                + r#"<fo:block id="i1" border="2pt solid black"/>"#,
            8,
            2,
            vec![],
        ),
        (
            block(page, &float("w0000"))
                + &block(i0, &float("w0001 w0002 w0003"))
                + &block("", "w0004"),
            5,
            1,
            vec![1],
        ),
        (
            block("", &(float("w0000 w0001") + &float("w0002")))
                + r#"<fo:block-container break-before="odd-page">"#
                + &block(i0, &float("w0003 w0004"))
                + "</fo:block-container>",
            5,
            1,
            vec![3],
        ),
    ];
    for (number, (fo, words, ids, breaks)) in cases.into_iter().enumerate() {
        let content = Content {
            rng: Rng(1),
            fo,
            words,
            ids,
        };
        for sizes in SIZES.into_iter().chain([[(200, 20), (150, 40)]]) {
            check(&content, &breaks, sizes, &format!("{number} {sizes:?}"));
        }
    }
}
