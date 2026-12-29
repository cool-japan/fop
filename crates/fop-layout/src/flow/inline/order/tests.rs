use super::*;

/// Edges of 1 with a space of 10. A number stands for the start of an object, the same
/// number once more for its end. `!` makes an object begin at the right.
fn line(source: &str) -> (Vec<Logical>, Vec<Edge>, Vec<u8>) {
    let (mut text, mut edges, mut runs) = (Vec::new(), Vec::new(), Vec::new());
    for item in source.split(' ') {
        let name = item.trim_end_matches('!');
        if let Ok(number) = name.parse::<u32>() {
            let first = !edges
                .iter()
                .any(|edge: &Edge| edge.frame == FrameId(number));
            text.push(Logical::Edge(edges.len()));
            edges.push(Edge {
                frame: FrameId(number),
                first,
                left: first != item.ends_with('!'),
                len: 1,
                space: 10,
                border: true,
            });
        } else if name == "." {
            text.push(Logical::Part(Part::Empty(text.len())));
        } else {
            // `a` has the level 0, `b` 1 and so on.
            let level = name.as_bytes()[0] - b'a';
            text.push(Logical::Part(Part::Run(runs.len())));
            runs.push(level);
        }
    }
    (text, edges, runs)
}

/// The order of the runs on the page, by rule L2 of UAX #9
fn reordered(levels: &[u8]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    for level in (1..=levels.iter().copied().max().unwrap_or(0)).rev() {
        let mut from = 0;
        while from < order.len() {
            let deep = order[from..]
                .iter()
                .take_while(|&&run| levels[run] >= level);
            let to = from + deep.count();
            order[from..to].reverse();
            from = to + 1;
        }
    }
    order
}

/// What stands on the page: letters for runs, brackets with the number of the object
fn shown(source: &str, base: u8) -> String {
    let (mut text, edges, levels) = line(source);
    let order = reordered(&levels);
    let mut at = vec![0; order.len()];
    for (place, &run) in order.iter().enumerate() {
        at[run] = place;
    }
    let mut names = vec![' '; order.len()];
    for (number, item) in text.iter_mut().enumerate() {
        if let Logical::Part(Part::Run(run)) = item {
            *run = at[*run];
            names[*run] = char::from(b'A' + number as u8);
        }
    }
    let visual_levels: Vec<u8> = order.iter().map(|&run| levels[run]).collect();
    let found = visual(&text, &edges, &visual_levels, base).into_iter();
    let found = found.map(|item| match item {
        Visual::Part(Part::Run(run)) => names[run].to_string(),
        Visual::Part(Part::Empty(_)) => ".".into(),
        Visual::Edge(edge) if edges[edge].left => format!("{}[", edges[edge].frame.0),
        Visual::Edge(edge) => format!("]{}", edges[edge].frame.0),
    });
    found.collect()
}

#[test]
fn edges_are_outside_of_their_objects() {
    // Letters are the places in the text.
    assert_eq!(shown("a 1 a 2 a 2 1 a", 0), "A1[C2[E]2]1H");
    // Text from right to left in one box
    assert_eq!(shown("a 1 b 1 a", 0), "A1[C]1E");
    // The end of a box before text of the other direction
    assert_eq!(shown("a 1 a 1 b a", 0), "A1[C]1EF");
    // Both directions in one box
    assert_eq!(shown("a 1 a b 1 a", 0), "A1[CD]1F");
    // A box that begins in the middle of text from right to left is parted: its last
    // part is on the right.
    assert_eq!(shown("b 1 b a 1 a", 0), "1[CAD]1F");
    // Objects from right to left begin at the right.
    assert_eq!(shown("b 1! b 1! b", 1), "E1[C]1A");
}

#[test]
fn empty_objects_stand_beside_the_text_around_them() {
    assert_eq!(shown("a 1 . 1 a", 0), "A1[.]1E");
    assert_eq!(shown("b 1! . 1! b", 1), "E1[.]1A");
    // Between two directions they are not in the inner one.
    assert_eq!(shown("a 1 . 1 b a", 0), "A1[.]1EF");
    assert_eq!(shown("a b 1 . 1 a", 0), "AB1[.]1F");
    assert_eq!(shown("1 . 1 b", 0), "1[.]1D");
    assert_eq!(shown("b 1 . 1", 0), "A1[.]1");
    assert_eq!(shown("1! . 1! b", 1), "D1[.]1");
    assert_eq!(shown("1 . 1 2 . 2", 0), "1[.]12[.]2");
}

/// An object of a line before ends here, and another one goes on.
#[test]
fn broken_objects_have_one_edge() {
    let (text, edges, levels) = line("a a 1 a 2 a");
    // The first number is an end here.
    let edges: Vec<Edge> = edges
        .into_iter()
        .map(|edge| match edge.frame {
            FrameId(1) => Edge {
                first: false,
                left: false,
                ..edge
            },
            _ => edge,
        })
        .collect();
    let found = visual(&text, &edges, &levels, 0);
    let places = found.iter().enumerate();
    let places: Vec<_> = places
        .filter_map(|(place, item)| match item {
            Visual::Edge(edge) => Some((place, edges[*edge].frame.0)),
            Visual::Part(_) => None,
        })
        .collect();
    assert_eq!(places, [(2, 1), (4, 2)]);
}

/// Lines from left to right, some objects of which begin or end in another line: the short
/// way gives what the long one does, and it is taken if every object has text.
#[test]
fn usual_lines_keep_their_order() {
    let mut seed = 7_u64;
    let mut below = |limit: u64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695);
        (seed >> 33) % limit
    };
    let mut kept = 0;
    for _ in 0..20_000 {
        let (mut text, mut edges) = (Vec::new(), Vec::new());
        let (mut open, mut runs, mut objects) = (vec![100, 101], 0, 0);
        for _ in 0..below(10) {
            let (frame, first) = match below(4) {
                0 => {
                    objects += 1;
                    open.push(objects);
                    (objects, true)
                }
                1 => match open.pop() {
                    Some(frame) => (frame, false),
                    None => continue,
                },
                _ => {
                    text.push(Logical::Part(Part::Run(runs)));
                    runs += 1;
                    continue;
                }
            };
            text.push(Logical::Edge(edges.len()));
            edges.push(Edge {
                frame: FrameId(frame),
                first,
                left: first,
                len: 1,
                space: 0,
                border: true,
            });
        }
        let levels = vec![0; runs];
        let found = rearranged(&text, &edges, &levels, 0);
        assert_eq!(visual(&text, &edges, &levels, 0), found, "{text:?}");
        kept += usize::from(!edges.is_empty() && keeps_order(&text, &edges, &levels, 0));
    }
    assert!(kept > 2_000, "{kept}");
}

/// Every line of up to three objects and six runs of three levels, against the rule itself:
/// the edges are beside the outermost parts of an object, and nothing is lost.
#[test]
fn random_lines_against_the_rule() {
    let mut seed = 1_u64;
    let mut below = |limit: u64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695);
        (seed >> 33) % limit
    };
    for _ in 0..20_000 {
        let (mut source, mut open, mut objects) = (Vec::new(), Vec::new(), 0);
        for _ in 0..below(12) {
            match below(4) {
                0 if objects < 4 => {
                    let name = format!("{objects}{}", ["", "!"][below(2) as usize]);
                    objects += 1;
                    source.push(name.clone());
                    open.push(name);
                    // No object is without a part.
                    source.push(["a", "b", "c", "."][below(4) as usize].to_owned());
                }
                1 => source.extend(open.pop()),
                _ => source.push(["a", "b", "c", "."][below(4) as usize].to_owned()),
            }
        }
        source.extend(std::iter::from_fn(|| open.pop()));
        if source.is_empty() {
            continue;
        }
        let source = source.join(" ");
        let (mut text, edges, levels) = line(&source);
        let order = reordered(&levels);
        for item in &mut text {
            if let Logical::Part(Part::Run(run)) = item {
                *run = order.iter().position(|at| at == run).unwrap_or_default();
            }
        }
        let levels: Vec<u8> = order.iter().map(|&run| levels[run]).collect();
        let base = below(2) as u8;
        let found = visual(&text, &edges, &levels, base);
        assert_eq!(found, rearranged(&text, &edges, &levels, base), "{source}");
        assert_eq!(found.len(), text.len(), "{source}");
        let at = |wanted: Visual| {
            let place = found.iter().position(|item| *item == wanted);
            place.unwrap_or_else(|| panic!("test: {wanted:?} in {source}"))
        };
        for (number, first) in edges.iter().enumerate().filter(|(_, edge)| edge.first) {
            let last = edges.iter().rposition(|edge| edge.frame == first.frame);
            let last = last.unwrap_or_default();
            let is = |edge: usize| move |item: &Logical| matches!(item, Logical::Edge(other) if *other == edge);
            let from = text.iter().position(is(number)).unwrap_or_default();
            let to = text.iter().position(is(last)).unwrap_or_default();
            let inside = text[from + 1..to].iter().map(|item| match *item {
                Logical::Part(part) => at(Visual::Part(part)),
                Logical::Edge(edge) => at(Visual::Edge(edge)),
            });
            let (left, right) = inside.fold((usize::MAX, 0), |(a, b), at| (a.min(at), b.max(at)));
            let ends = [at(Visual::Edge(number)), at(Visual::Edge(last))];
            let [start, end] = if first.left { ends } else { [ends[1], ends[0]] };
            // Between an edge and the outermost part are only edges of objects around it
            // or in it, never a part.
            assert!(start < left && end > right, "{source} {base}: {found:?}");
            let is_edge = |item: &Visual| matches!(item, Visual::Edge(_));
            assert!(found[start..left].iter().all(is_edge), "{source}");
            assert!(found[right + 1..=end].iter().all(is_edge), "{source}");
        }
    }
}
