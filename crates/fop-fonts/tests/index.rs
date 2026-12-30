//! What gets into the index, in which order, and what is reported

#![cfg(feature = "system-fonts")]

#[allow(dead_code)]
mod support;

use fop_context::{CancelToken, Context, Limits, StopReason};
use fop_fonts::{
    FontKey, FontRequest, FontSet, FontSetBuilder, FontSource, FontTriplet, HanForms, Origin, Slant,
};
use std::path::Path;
use std::sync::Arc;
use support::build_font::{collection, FontBuilder};
use support::{context, events, pdf};

fn write(dir: &Path, name: &str, bytes: &[u8]) {
    let path = dir.join(name);
    let parent = path.parent().expect("test: a directory");
    std::fs::create_dir_all(parent).expect("test: directory");
    std::fs::write(path, bytes).expect("test: write");
}

fn families(set: &FontSet) -> Vec<String> {
    let name = |face: &fop_fonts::FaceRecord| face.families[0].to_string();
    set.faces().map(|(_, face)| name(face)).collect()
}

/// Files are created in an order that is not the sorted one.
fn font_directory() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("test: temporary directory");
    let font = |name: &str| FontBuilder::new(name).chars("aЖ", 500);
    write(dir.path(), "z.ttf", &font("Z").build());
    write(dir.path(), "b/deep/x.OTF", &font("X").build());
    write(dir.path(), "a.ttc", &collection(&[font("A1"), font("A0")]));
    write(dir.path(), "m.otc", &font("M").build());
    write(dir.path(), "readme.txt", b"no font");
    write(dir.path(), "b/c.ttf", &font("C").build());
    dir
}

#[test]
fn two_scans_give_equal_keys() {
    let dir = font_directory();
    let scan = || {
        let (ctx, sink) = context();
        let set = FontSetBuilder::new().add_directory(dir.path(), true);
        let set = set.build(&ctx).expect("test: not stopped");
        assert_eq!(events(&sink, "path"), []);
        let view = pdf(Arc::clone(&set));
        let chosen: Vec<FontKey> = ["Z", "X", "C", "A0"]
            .map(|name| view.choose(&ctx, &FontRequest::new(name)))
            .into_iter()
            .map(|fonts| fonts.expect("test: a font").primary())
            .collect();
        let fonts = view.choose(&ctx, &FontRequest::new("Helvetica"));
        let runs = view.font_runs(
            &ctx,
            &fonts.expect("test: a font"),
            "Ж",
            HanForms::Japanese,
            None,
        );
        (families(&set), chosen, runs.expect("test: not stopped"))
    };
    let first = scan();
    assert_eq!(first.0, ["A1", "A0", "C", "X", "M", "Z"]);
    let positions = first.1.iter().map(|key| match key {
        FontKey::Face(id) => id.position(),
        FontKey::Standard(_) => usize::MAX,
    });
    assert_eq!(positions.collect::<Vec<_>>(), [5, 3, 2, 1]);
    assert_eq!(first, scan());
}

#[test]
fn only_the_directory_itself_without_recursion() {
    let dir = font_directory();
    let (ctx, _) = context();
    let set = FontSetBuilder::new().add_directory(dir.path(), false);
    let set = set.build(&ctx).expect("test: not stopped");
    assert_eq!(families(&set), ["A1", "A0", "M", "Z"]);
}

#[test]
fn single_fonts_precede_directories() {
    let dir = font_directory();
    let (ctx, sink) = context();
    let set = FontSetBuilder::new()
        .add_directory(&dir.path().join("b"), false)
        .add_bytes(FontBuilder::new("C").build().into())
        .add_file(&dir.path().join("z.ttf"));
    let set = set.build(&ctx).expect("test: not stopped");
    assert_eq!(families(&set), ["C", "Z", "C"]);
    let origins: Vec<Origin> = set.faces().map(|(_, face)| face.origin).collect();
    assert_eq!(
        origins,
        [Origin::Explicit, Origin::Explicit, Origin::Directory]
    );
    let duplicate = "C, weight 400, Normal, Normal".to_owned();
    assert_eq!(events(&sink, "face"), [("fonts.duplicate-face", duplicate)]);
    let chosen = pdf(set).choose(&ctx, &FontRequest::new("c"));
    let FontKey::Face(id) = chosen.expect("test: a font").primary() else {
        panic!("a face was expected");
    };
    assert_eq!(id.position(), 0);
}

#[cfg(unix)]
#[test]
fn a_circle_of_links_ends_and_adds_nothing_twice() {
    use std::os::unix::fs::symlink;
    let dir = font_directory();
    symlink(dir.path(), dir.path().join("b/again")).expect("test: link");
    symlink(dir.path().join("z.ttf"), dir.path().join("b/z.ttf")).expect("test: link");
    let (ctx, sink) = context();
    let set = FontSetBuilder::new()
        .add_directory(dir.path(), true)
        .add_directory(&dir.path().join("b"), true);
    let set = set.build(&ctx).expect("test: not stopped");
    assert_eq!(families(&set), ["A1", "A0", "C", "X", "Z", "M"]);
    assert_eq!(events(&sink, "face"), []);
}

#[test]
fn unusable_files_are_reported_and_left_out() {
    let dir = tempfile::tempdir().expect("test: temporary directory");
    let good = FontBuilder::new("Good").char('a', 500);
    write(dir.path(), "good.ttf", &good.build());
    write(dir.path(), "empty.ttf", b"");
    write(dir.path(), "text.ttf", b"this is not a font at all");
    let pictures = good.clone().without(b"glyf").without(b"loca");
    write(dir.path(), "pictures.ttf", &pictures.build());
    write(
        dir.path(),
        "without-cmap.ttf",
        &good.clone().without(b"cmap").build(),
    );
    let (ctx, sink) = context();
    let set = FontSetBuilder::new()
        .add_file(&dir.path().join("missing.ttf"))
        .add_bytes([0; 3].into())
        .add_directory(dir.path(), true)
        .add_directory(&dir.path().join("nowhere"), true);
    let set = set.build(&ctx).expect("test: not stopped");
    assert_eq!(families(&set), ["Good"]);
    let found = sink.take();
    let names: Vec<String> = found
        .iter()
        .map(|event| {
            assert_eq!(event.id.as_str(), "fonts.unreadable");
            // Messages have no directories; the parameter has them.
            let root = dir.path().display().to_string();
            assert!(!event.message.contains(&root), "{}", event.message);
            let path = event.param("path").map(|path| path.replace(&root, ""));
            path.or(event.param("font").map(Into::into))
                .expect("test: a name")
                .replace('\\', "/")
        })
        .collect();
    assert_eq!(
        names,
        [
            "/missing.ttf",
            "number 2",
            "/empty.ttf",
            "/pictures.ttf",
            "/text.ttf",
            "/without-cmap.ttf",
            "/nowhere"
        ]
    );
    assert_eq!(
        found[3].message,
        "cannot use the font pictures.ttf: the font has no outlines, only pictures"
    );
}

/// Opening a pipe waits for a writer, and the device never ends.
#[cfg(unix)]
#[test]
fn pipes_and_devices_are_not_opened() {
    let dir = tempfile::tempdir().expect("test: temporary directory");
    let pipe = dir.path().join("pipe.ttf");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.expect("test: mkfifo").success());
    std::os::unix::fs::symlink("/dev/zero", dir.path().join("zero.ttf")).expect("test: link");
    let (ctx, sink) = context();
    let set = FontSetBuilder::new().add_directory(dir.path(), true);
    let set = set.build(&ctx).expect("test: not stopped");
    assert_eq!(set.faces().len(), 0);
    let reason = ("fonts.unreadable", "not a regular file".to_owned());
    assert_eq!(events(&sink, "reason"), [reason.clone(), reason]);
}

#[test]
fn limits_and_cancellation() {
    let font: Arc<[u8]> = FontBuilder::new("Test").build().into();
    let length = font.len() as u64;
    for (maximum, faces) in [(length, 1), (length - 1, 0)] {
        let limits = Limits::default().with_max_resource_bytes(Some(maximum));
        let ctx = Context::builder().limits(limits).build();
        let set = FontSetBuilder::new().add_bytes(font.clone());
        let set = set.build(&ctx.expect("test: context"));
        assert_eq!(set.expect("test: not stopped").faces().len(), faces);
    }
    let token = CancelToken::default();
    let ctx = Context::builder().cancel_token(token.clone()).build();
    token.cancel();
    let set = FontSetBuilder::new().add_bytes(font);
    let result = set.build(&ctx.expect("test: context"));
    assert_eq!(result.err(), Some(StopReason::Cancelled));
}

#[test]
fn a_font_without_names_is_called_like_its_file() {
    let dir = tempfile::tempdir().expect("test: temporary directory");
    let font = FontBuilder::new("x").without(b"name").build();
    write(dir.path(), "Nameless.ttf", &font);
    let (ctx, _) = context();
    let set = FontSetBuilder::new().add_file(&dir.path().join("Nameless.ttf"));
    let set = set.build(&ctx).expect("test: not stopped");
    assert_eq!(set.families().collect::<Vec<_>>(), ["Nameless"]);
}

/// The file was a font when it was indexed.
#[test]
fn a_file_that_has_gone_does_no_harm() {
    let dir = tempfile::tempdir().expect("test: temporary directory");
    write(
        dir.path(),
        "a.ttf",
        &FontBuilder::new("A").char('Ж', 500).build(),
    );
    let (ctx, _) = context();
    let set = FontSetBuilder::new().add_directory(dir.path(), true);
    let set = set.build(&ctx).expect("test: not stopped");
    dir.close().expect("test: remove");
    let (id, _) = set.faces().next().expect("test: a face");
    assert!(set.face(id).is_none());
    assert_eq!(set.metrics(FontKey::Face(id)).units_per_em, 1000);
}

/// A configuration names each face of a collection, which can have 20 MB.
#[test]
fn mapped_faces_of_a_file_share_its_bytes() {
    let dir = tempfile::tempdir().expect("test: temporary directory");
    let fonts = [FontBuilder::new("One"), FontBuilder::new("Two")];
    write(dir.path(), "both.ttc", &collection(&fonts));
    let source = FontSource::File(dir.path().join("both.ttc"));
    let triplet = |family: &str| FontTriplet {
        family: family.into(),
        weight: 400,
        slant: Slant::Normal,
    };
    let (ctx, sink) = context();
    let set = FontSetBuilder::new()
        .map_face(triplet("Mine"), source.clone(), 0)
        .map_face(triplet("Yours"), source, 1)
        .add_directory(dir.path(), true);
    let set = set.build(&ctx).expect("test: not stopped");
    // Mapped faces do not take the place of the file in its directory.
    assert_eq!(families(&set), ["Mine", "Yours", "One", "Two"]);
    assert_eq!(events(&sink, "face"), []);
    let data = |family: &str| {
        let mut faces = set.faces();
        let found = faces.find(|(_, face)| *face.families[0] == *family);
        let face = found.and_then(|(id, _)| set.face(id));
        Arc::clone(face.expect("test: a loaded face").data())
    };
    assert!(Arc::ptr_eq(&data("Mine"), &data("Yours")));
}

#[test]
fn a_file_and_its_directory_are_no_duplicates() {
    let dir = font_directory();
    let (ctx, sink) = context();
    let set = FontSetBuilder::new()
        .add_directory(dir.path(), false)
        .add_file(&dir.path().join("m.otc"));
    let set = set.build(&ctx).expect("test: not stopped");
    assert_eq!(families(&set), ["M", "A1", "A0", "Z"]);
    assert_eq!(events(&sink, "face"), []);
}

#[cfg(unix)]
#[test]
fn closed_directories_and_broken_links_are_reported() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let dir = tempfile::tempdir().expect("test: temporary directory");
    write(dir.path(), "a.ttf", &FontBuilder::new("A").build());
    symlink("nowhere", dir.path().join("broken.ttf")).expect("test: link");
    let closed = dir.path().join("closed");
    std::fs::create_dir(&closed).expect("test: directory");
    let mode = |mode| {
        let permissions = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&closed, permissions).expect("test: permissions");
    };
    mode(0);
    // Nothing is closed to the administrator.
    let is_closed = std::fs::read_dir(&closed).is_err();
    let (ctx, sink) = context();
    let set = FontSetBuilder::new().add_directory(dir.path(), true);
    let set = set.build(&ctx).expect("test: not stopped");
    mode(0o700);
    assert_eq!(families(&set), ["A"]);
    let paths = events(&sink, "path").into_iter().map(|(id, path)| {
        assert_eq!(id, "fonts.unreadable");
        path.replace(&dir.path().display().to_string(), "")
    });
    let expected: &[&str] = if is_closed {
        &["/broken.ttf", "/closed"]
    } else {
        &["/broken.ttf"]
    };
    assert_eq!(paths.collect::<Vec<_>>(), expected);
}

/// The number of Arabic is 0x0401, that of English 0x0409.
#[test]
fn the_english_name_comes_first() {
    let font = FontBuilder::new("Amiri").name_in(0x0401, 1, "أميري");
    let (ctx, _) = context();
    let set = FontSetBuilder::new().add_bytes(font.build().into());
    let set = set.build(&ctx).expect("test: not stopped");
    let (_, face) = set.faces().next().expect("test: a face");
    let names: Vec<&str> = face.families.iter().map(|name| &**name).collect();
    assert_eq!(names, ["Amiri", "أميري"]);
}
