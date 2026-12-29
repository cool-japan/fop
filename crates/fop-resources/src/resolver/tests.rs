use super::*;
use crate::AccessPolicy;

fn uri(text: &str) -> Uri {
    Uri::parse(text).expect("test: valid URI")
}

fn load(
    resolver: &dyn ResourceResolver,
    uri: &Uri,
    max_bytes: u64,
) -> Result<Vec<u8>, ResourceError> {
    let request = ResourceRequest {
        uri,
        kind: ResourceKind::Image,
        max_bytes,
    };
    resolver.resolve(&request).map(|data| data.bytes.to_vec())
}

fn memory(resources: &[(&str, &[u8])]) -> MemoryResolver {
    let mut resolver = MemoryResolver::new();
    for (name, bytes) in resources {
        resolver.insert(&uri(name), *bytes);
    }
    resolver
}

/// Gives the same answer to everything
struct Always(Result<ResourceData, ResourceError>);

impl ResourceResolver for Always {
    fn resolve(&self, _: &ResourceRequest<'_>) -> Result<ResourceData, ResourceError> {
        self.0.clone()
    }
}

#[test]
fn resolvers_can_be_shared_between_threads() {
    fn check<T: Send + Sync + 'static>() {}
    check::<PolicyResolver>();
    check::<Arc<dyn ResourceResolver>>();
}

#[test]
fn memory_ignores_fragments_and_keeps_the_limit() {
    let mut resolver = memory(&[("app:a#1", b"abc")]);
    assert_eq!(load(&resolver, &uri("app:a#2"), 3), Ok(b"abc".to_vec()));
    assert_eq!(
        load(&resolver, &uri("app:a"), 2),
        Err(ResourceError::TooLarge { maximum: 2 })
    );
    assert_eq!(
        load(&resolver, &uri("app:b"), 9),
        Err(ResourceError::NotFound)
    );
    resolver.insert(&uri("app:a"), *b"new");
    assert_eq!(load(&resolver, &uri("app:a"), 3), Ok(b"new".to_vec()));
}

#[test]
fn a_chain_goes_on_only_after_not_found() {
    let chain = |first| {
        let second = memory(&[("app:a", b"second")]);
        ChainResolver::new([Arc::new(Always(Err(first))) as _, Arc::new(second) as _])
    };
    let a = uri("app:a");
    assert_eq!(
        load(&chain(ResourceError::NotFound), &a, 9),
        Ok(b"second".to_vec())
    );
    for error in [
        ResourceError::Denied,
        ResourceError::NotAFile,
        ResourceError::TooLarge { maximum: 1 },
        ResourceError::UnsupportedScheme("app".to_string()),
        ResourceError::Io(std::io::ErrorKind::TimedOut),
    ] {
        assert_eq!(load(&chain(error.clone()), &a, 9), Err(error));
    }
    assert_eq!(
        load(&chain(ResourceError::NotFound), &uri("app:b"), 9),
        Err(ResourceError::NotFound)
    );
    assert_eq!(
        load(&ChainResolver::default(), &a, 9),
        Err(ResourceError::NotFound)
    );
}

#[test]
fn deny_all() {
    assert_eq!(
        load(&DenyAll, &uri("data:,a"), 9),
        Err(ResourceError::Denied)
    );
    let resolver =
        PolicyResolver::new(&AccessPolicy::deny_all(), []).expect("test: no directories");
    for resolver in [resolver, PolicyResolver::default()] {
        assert_eq!(load(&resolver, &uri("data:,a"), 9), Ok(b"a".to_vec()));
        for missing_or_not in ["file:///C:/", "file:///C:/no/such/file"] {
            assert_eq!(
                load(&resolver, &uri(missing_or_not), 9),
                Err(ResourceError::Denied)
            );
        }
    }
}

#[test]
fn a_kind_is_denied_wherever_it_comes_from() {
    let policy = AccessPolicy::any_local_file().allow_kind(ResourceKind::Image, false);
    let added = Arc::new(memory(&[("app:a", b"a")]));
    let resolver = PolicyResolver::new(&policy, [added as _]).expect("test: no directories");
    let mut names = vec!["app:a", "data:,a"];
    if cfg!(feature = "fs") {
        names.push("file:///C:/");
    }
    for name in names {
        assert_eq!(
            load(&resolver, &uri(name), 9),
            Err(ResourceError::Denied),
            "{name}"
        );
        let a = uri(name);
        let as_font = ResourceRequest {
            uri: &a,
            kind: ResourceKind::Font,
            max_bytes: 9,
        };
        assert_ne!(
            resolver.resolve(&as_font),
            Err(ResourceError::Denied),
            "{name}"
        );
    }
}

/// A resolver of the caller may ignore the limit.
#[test]
fn the_limit_holds_for_resolvers_of_the_caller() {
    let data = ResourceData {
        bytes: Arc::from(*b"abc"),
        media_type: Some("image/png".to_string()),
    };
    let resolver =
        PolicyResolver::new(&AccessPolicy::deny_all(), [Arc::new(Always(Ok(data))) as _])
            .expect("test: no directories");
    assert_eq!(
        load(&resolver, &uri("app:a"), 2),
        Err(ResourceError::TooLarge { maximum: 2 })
    );
    assert_eq!(load(&resolver, &uri("app:a"), 3), Ok(b"abc".to_vec()));
}

/// A server that nobody may connect to
#[test]
fn nothing_uses_the_network() {
    let server = std::net::TcpListener::bind("127.0.0.1:0").expect("test: local port");
    server.set_nonblocking(true).expect("test: nonblocking");
    let port = server.local_addr().expect("test: address").port();
    let resolver =
        PolicyResolver::new(&AccessPolicy::any_local_file(), []).expect("test: no directories");
    for scheme in ["http", "https", "ftp", "jar"] {
        assert_eq!(
            load(
                &resolver,
                &uri(&format!("{scheme}://127.0.0.1:{port}/a")),
                9
            ),
            Err(ResourceError::UnsupportedScheme(scheme.to_string()))
        );
    }
    let share = uri(&format!("file://127.0.0.1:{port}/a"));
    assert!(matches!(
        load(&resolver, &share, 9),
        Err(ResourceError::Invalid(_)) | Err(ResourceError::Denied)
    ));
    let nobody = server.accept().expect_err("test: a connection");
    assert_eq!(nobody.kind(), std::io::ErrorKind::WouldBlock);
}

#[test]
fn events_of_errors() {
    for (error, name) in [
        (ResourceError::Denied, "resources.denied"),
        (ResourceError::NotFound, "resources.not-found"),
        (
            ResourceError::from(UriError::Relative),
            "resources.not-found",
        ),
        (
            ResourceError::TooLarge { maximum: 1 },
            "resources.too-large",
        ),
        (
            ResourceError::UnsupportedScheme("x".to_string()),
            "resources.unsupported-scheme",
        ),
    ] {
        assert_eq!(error.event_id().as_str(), name);
    }
    // The hint for a document without a base URI
    let hint = ResourceError::from(UriError::Relative).to_string();
    assert!(hint.contains("no base URI"), "{hint}");
}

#[cfg(feature = "fs")]
mod files {
    use super::*;
    use std::fs;
    use std::path::Path;
    use tempfile::TempDir;

    /// ```text
    /// allowed/logo.png      "logo"
    /// allowed/sub/deep.png  "deep"
    /// secret/key            "secret"
    /// allowed-too/key       "secret"
    /// ```
    fn directories() -> TempDir {
        let place = tempfile::tempdir().expect("test: temporary directory");
        for (path, content) in [
            ("allowed/logo.png", "logo"),
            ("allowed/sub/deep.png", "deep"),
            ("secret/key", "secret"),
            // Its name begins like that of the allowed directory.
            ("allowed-too/key", "secret"),
        ] {
            let path = place.path().join(path);
            let parent = path.parent().expect("test: has a parent");
            fs::create_dir_all(parent).expect("test: directory");
            fs::write(path, content).expect("test: file");
        }
        place
    }

    fn below(root: impl Into<std::path::PathBuf>) -> DirectoryResolver {
        DirectoryResolver::new(&AccessPolicy::below([root.into()])).expect("test: root exists")
    }

    fn of_file(path: &Path) -> Uri {
        Uri::from_file_path(path).expect("test: absolute path")
    }

    /// Loads a reference relative to the allowed directory. The reference is
    /// appended as text, so that dot segments reach the resolver.
    fn load_below(place: &TempDir, reference: &str) -> Result<Vec<u8>, ResourceError> {
        let allowed = place.path().join("allowed");
        let base = of_file(&allowed);
        load(&below(allowed), &uri(&format!("{base}/{reference}")), 100)
    }

    #[test]
    fn files_below_the_root() {
        let place = directories();
        for (reference, content) in [
            ("logo.png", "logo"),
            ("logo.png?v=1#x", "logo"),
            ("sub/deep.png", "deep"),
            ("sub/../logo.png", "logo"),
            ("%6Cogo.png", "logo"),
            // There is no `none`, but a URI does not ask for it.
            ("none/../logo.png", "logo"),
        ] {
            let result = load_below(&place, reference);
            assert_eq!(result, Ok(content.as_bytes().to_vec()), "{reference}");
        }
        for reference in ["none.png", "none/logo.png", "logo.png/x"] {
            let result = load_below(&place, reference);
            assert_eq!(result, Err(ResourceError::NotFound), "{reference}");
        }
        for reference in ["", "sub"] {
            let result = load_below(&place, reference);
            assert_eq!(result, Err(ResourceError::NotAFile), "{reference}");
        }
    }

    #[test]
    fn denied_and_missing_are_the_same_outside() {
        let place = directories();
        for reference in [
            // Present
            "../secret/key",
            "%2e%2e/secret/key",
            "%2E./secret/key",
            "sub/../../secret/key",
            "../allowed-too/key",
            "../secret",
            "..",
            "../../../../../../../../../../../../../../",
            // Missing
            "../secret/none",
            "../none/key",
            "../secret/key/none",
            "%2e%2e/none",
        ] {
            let result = load_below(&place, reference);
            assert_eq!(result, Err(ResourceError::Denied), "{reference}");
        }
        assert!(matches!(
            load_below(&place, "..%2Fsecret%2Fkey"),
            Err(ResourceError::Invalid(_))
        ));
    }

    /// With the rules of the system, only the first of the two would be found.
    #[test]
    fn a_way_through_other_directories_does_not_show_them() {
        let place = directories();
        for directory in ["secret", "none"] {
            let result = load_below(&place, &format!("../{directory}/%2e%2e/allowed/logo.png"));
            assert_eq!(result, Ok(b"logo".to_vec()), "{directory}");
        }
    }

    #[test]
    fn the_limit_is_on_the_size_of_the_file() {
        let place = directories();
        let logo = place.path().join("allowed/logo.png");
        let resolver = below(place.path());
        assert_eq!(load(&resolver, &of_file(&logo), 4), Ok(b"logo".to_vec()));
        assert_eq!(
            load(&resolver, &of_file(&logo), 3),
            Err(ResourceError::TooLarge { maximum: 3 })
        );
        assert!(load(&resolver, &of_file(&logo), u64::MAX).is_ok());
    }

    #[test]
    fn a_file_as_root_allows_only_itself() {
        let place = directories();
        let logo = place.path().join("allowed/logo.png");
        let resolver = below(&logo);
        assert_eq!(load(&resolver, &of_file(&logo), 9), Ok(b"logo".to_vec()));
        for other in ["allowed/sub/deep.png", "allowed/none"] {
            let other = of_file(&place.path().join(other));
            assert_eq!(load(&resolver, &other, 9), Err(ResourceError::Denied));
        }
    }

    #[test]
    fn a_root_that_is_missing_is_an_error() {
        let place = directories();
        let missing = place.path().join("none");
        let policy = AccessPolicy::below([place.path().to_path_buf(), missing.clone()]);
        let error = PolicyResolver::new(&policy, []).expect_err("test: missing root");
        assert_eq!(error.path, missing);
        assert_eq!(error.source.kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn any_local_file() {
        let place = directories();
        let resolver =
            PolicyResolver::new(&AccessPolicy::any_local_file(), []).expect("test: no roots");
        let key = of_file(&place.path().join("secret/key"));
        assert_eq!(load(&resolver, &key, 9), Ok(b"secret".to_vec()));
        let none = of_file(&place.path().join("secret/none"));
        assert_eq!(load(&resolver, &none, 9), Err(ResourceError::NotFound));
    }

    #[test]
    fn added_resources_come_before_files() {
        let place = directories();
        let logo = of_file(&place.path().join("allowed/logo.png"));
        let deep = of_file(&place.path().join("allowed/sub/deep.png"));
        let added = Arc::new(memory(&[(logo.as_str(), b"added")]));
        let policy = AccessPolicy::below([place.path().join("allowed")]);
        let resolver = PolicyResolver::new(&policy, [added as _]).expect("test: root exists");
        assert_eq!(load(&resolver, &logo, 9), Ok(b"added".to_vec()));
        assert_eq!(load(&resolver, &deep, 9), Ok(b"deep".to_vec()));
    }

    #[test]
    fn a_chain_goes_on_after_a_directory() {
        let place = directories();
        let files = Arc::new(below(place.path().join("allowed")));
        let added = Arc::new(memory(&[("app:a", b"a")]));
        let chain = ChainResolver::new([files as _, added as _]);
        assert_eq!(load(&chain, &uri("app:a"), 9), Ok(b"a".to_vec()));
        assert_eq!(
            load(&chain, &of_file(&place.path().join("secret/key")), 9),
            Err(ResourceError::Denied)
        );
    }

    #[cfg(unix)]
    mod unix {
        use super::*;
        use std::os::unix::fs::symlink;
        use std::os::unix::net::UnixListener;
        use std::process::Command;
        use std::sync::mpsc;
        use std::time::Duration;

        fn link(place: &TempDir, target: impl AsRef<Path>, name: &str) {
            symlink(target, place.path().join("allowed").join(name)).expect("test: link");
        }

        #[test]
        fn links_out_of_the_root() {
            let place = directories();
            link(&place, "../secret/key", "to-file");
            link(&place, place.path().join("secret"), "to-directory");
            link(&place, "to-directory", "to-link");
            link(&place, "../secret/none", "to-nothing");
            link(&place, "circle", "circle");
            link(&place, "/dev/zero", "to-device");
            for reference in [
                "to-file",
                "to-directory/key",
                "to-link/key",
                "to-directory",
                "to-device",
                // Missing, and must look the same
                "to-nothing",
                "to-directory/none",
                "to-link/none",
                "circle",
            ] {
                let result = load_below(&place, reference);
                assert_eq!(result, Err(ResourceError::Denied), "{reference}");
            }
        }

        /// Two places are equal inside of the root, and differ outside of it. No
        /// reference may get different answers.
        #[test]
        fn random_references_show_nothing_of_the_outside() {
            let places = [directories(), directories()];
            for name in ["secret", "allowed-too"] {
                let outside = places[1].path().join(name);
                fs::remove_dir_all(outside).expect("test: remove");
            }
            for place in &places {
                for (target, name) in [
                    ("../secret", "out"),
                    ("../secret/key", "out-key"),
                    ("out", "out-again"),
                    ("sub", "in"),
                    ("..", "up"),
                    ("circle", "circle"),
                ] {
                    link(place, target, name);
                }
            }
            let names = [
                "logo.png",
                "sub",
                "deep.png",
                "in",
                "out",
                "out-key",
                "out-again",
                "up",
                "circle",
                "none",
                "secret",
                "key",
                "allowed",
                "allowed-too",
                "..",
                "%2e%2e",
                "%2E.",
                ".",
                "",
            ];
            let mut state = 7_u64;
            let mut random = |limit: usize| {
                // Knuth's MMIX generator, whose upper bits are the good ones
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                usize::try_from(state >> 33).expect("test: 31 bits") % limit
            };
            let (mut loaded, mut missing, mut denied) = (0, 0, 0);
            for _ in 0..5_000 {
                let count = 1 + random(5);
                let segments: Vec<&str> = (0..count).map(|_| names[random(names.len())]).collect();
                let reference = segments.join("/");
                let result = load_below(&places[0], &reference);
                assert_eq!(result, load_below(&places[1], &reference), "{reference}");
                match result {
                    Ok(content) => {
                        assert!(content == b"logo" || content == b"deep", "{reference}");
                        loaded += 1;
                    }
                    Err(ResourceError::NotFound) => missing += 1,
                    Err(ResourceError::Denied) => denied += 1,
                    Err(error) => assert_eq!(error, ResourceError::NotAFile, "{reference}"),
                }
            }
            assert!(loaded.min(missing).min(denied) > 100);
        }

        #[test]
        fn links_inside_of_the_root() {
            let place = directories();
            link(&place, "sub/deep.png", "to-file");
            link(&place, "sub", "to-directory");
            assert_eq!(load_below(&place, "to-file"), Ok(b"deep".to_vec()));
            assert_eq!(
                load_below(&place, "to-directory/deep.png"),
                Ok(b"deep".to_vec())
            );
            assert_eq!(
                load_below(&place, "to-directory/none"),
                Err(ResourceError::NotFound)
            );
        }

        /// As where the temporary directory itself is a link
        #[test]
        fn a_root_can_be_a_link() {
            let place = directories();
            let alias = place.path().join("alias");
            symlink("allowed", &alias).expect("test: link");
            for root in [&alias, &place.path().join("allowed")] {
                for logo in ["alias/logo.png", "allowed/logo.png"] {
                    let logo = of_file(&place.path().join(logo));
                    assert_eq!(load(&below(root), &logo, 9), Ok(b"logo".to_vec()));
                }
            }
        }

        /// Reading would never end, or never begin.
        #[test]
        fn devices_pipes_and_sockets() {
            let place = directories();
            let pipe = place.path().join("allowed/pipe");
            let made = Command::new("mkfifo").arg(&pipe).status();
            assert!(made.expect("test: mkfifo").success());
            let socket = place.path().join("allowed/socket");
            let _listener = UnixListener::bind(&socket).expect("test: socket");

            let (sender, receiver) = mpsc::channel();
            let paths = [pipe, socket, "/dev/zero".into()];
            std::thread::spawn(move || {
                let resolver = PolicyResolver::new(&AccessPolicy::any_local_file(), [])
                    .expect("test: no roots");
                for path in paths {
                    let result = load(&resolver, &of_file(&path), 100);
                    sender.send((path, result)).expect("test: receiver");
                }
            });
            for _ in 0..3 {
                let (path, result) = receiver
                    // It would wait for ever, not only for long on a busy computer.
                    .recv_timeout(Duration::from_secs(600))
                    .expect("test: does not wait for the pipe");
                let path = path.display();
                assert_eq!(result, Err(ResourceError::NotAFile), "{path}");
            }
        }

        /// The length of a file is not to be trusted.
        #[cfg(target_os = "linux")]
        #[test]
        fn files_without_a_length() {
            let resolver =
                PolicyResolver::new(&AccessPolicy::any_local_file(), []).expect("test: no roots");
            let version = uri("file:///proc/version");
            let content = load(&resolver, &version, 10_000).expect("test: readable");
            assert!(content.starts_with(b"Linux"));
            assert_eq!(
                load(&resolver, &version, 5),
                Err(ResourceError::TooLarge { maximum: 5 })
            );
        }
    }
}
