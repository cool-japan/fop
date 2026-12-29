//! Translation of Apache FOP (Java) command lines.
//!
//! Apache FOP spells its options as single-dash words (`-fo`, `-pdf`,
//! `-noprint`). A GNU-style parser reads such a word as a cluster of one-letter
//! options, so `-out` would become `-o` with the owner password `ut`. This
//! module therefore runs before clap: it rewrites every known Java option to
//! its double-dash form and rejects every single-dash word it does not know.

use clap::{ArgAction, CommandFactory};
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};

use crate::cli::Cli;

/// What to do with an Apache FOP option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    /// No argument.
    Flag(&'static str),
    /// One mandatory argument. As in Java, a word that starts with `-` is the
    /// next option, not the argument; a lone `-` means stdin or stdout.
    Value(&'static str),
    /// A password. Java treats it as empty when another option follows.
    Password(&'static str),
    /// Two arguments that are taken as they are.
    Pair(&'static str),
    /// `-pdfa1b file`: a PDF file with the PDF/A-1b profile.
    PdfA1b,
    /// `-pdfprofile name`.
    PdfProfile,
    /// `-v`: prints the version; with other options Java goes on to convert.
    Verbose,
    /// Known to Apache FOP, but this program cannot do it.
    Unsupported(&'static str),
}

const NO_AREA_TREE: &str = "area tree and intermediate format XML are not supported";
const NO_FORMAT: &str = "this output format is not supported; \
                         use -pdf, -ps, -svg, -png, -txt or -out <mime> <file>";
const NO_VIEWER: &str = "there is no print or preview window; write a PDF file instead";

/// The options of `org.apache.fop.cli.CommandLineOptions`, plus the obvious
/// single-dash spellings of `--jpeg` and `--help`.
const APACHE_OPTIONS: &[(&str, Rule)] = &[
    // Input
    ("-fo", Rule::Value("--fo")),
    ("-xml", Rule::Value("--xml")),
    ("-xsl", Rule::Value("--xsl")),
    ("-param", Rule::Pair("--param")),
    ("-atin", Rule::Unsupported(NO_AREA_TREE)),
    ("-ifin", Rule::Unsupported(NO_AREA_TREE)),
    (
        "-imagein",
        Rule::Unsupported("an image cannot be the input; reference it from an XSL-FO document"),
    ),
    // Output
    ("-pdf", Rule::Value("--pdf")),
    ("-pdfa1b", Rule::PdfA1b),
    ("-ps", Rule::Value("--ps")),
    ("-svg", Rule::Value("--svg")),
    ("-png", Rule::Value("--png")),
    ("-jpeg", Rule::Value("--jpeg")),
    ("-jpg", Rule::Value("--jpeg")),
    ("-txt", Rule::Value("--txt")),
    ("-pcl", Rule::Value("--pcl")),
    ("-out", Rule::Pair("--out")),
    (
        "-at",
        Rule::Unsupported(
            "-at writes the area tree as XML in Apache FOP, which is not supported; \
             to choose the output format by MIME type, use -out <mime> <file>",
        ),
    ),
    ("-if", Rule::Unsupported(NO_AREA_TREE)),
    ("-foout", Rule::Value("--foout")),
    ("-tiff", Rule::Unsupported(NO_FORMAT)),
    ("-rtf", Rule::Unsupported(NO_FORMAT)),
    ("-afp", Rule::Unsupported(NO_FORMAT)),
    ("-mif", Rule::Unsupported(NO_FORMAT)),
    ("-awt", Rule::Unsupported(NO_VIEWER)),
    ("-print", Rule::Unsupported(NO_VIEWER)),
    ("-copies", Rule::Unsupported(NO_VIEWER)),
    // General
    ("-c", Rule::Value("--config")),
    ("-d", Rule::Flag("--debug")),
    ("-q", Rule::Flag("--quiet")),
    ("-v", Rule::Verbose),
    ("-version", Rule::Flag("--version")),
    ("-help", Rule::Flag("--help")),
    ("-r", Rule::Flag("--relaxed")),
    ("-dpi", Rule::Value("--dpi")),
    (
        "-x",
        Rule::Unsupported(
            "the configuration cannot be shown; --verbose names all entries of the file \
             that have no effect",
        ),
    ),
    (
        "-l",
        Rule::Unsupported("messages are available in English only"),
    ),
    ("-s", Rule::Unsupported(NO_AREA_TREE)),
    (
        "-nocs",
        Rule::Unsupported("the processing of complex scripts cannot be switched off"),
    ),
    ("-cache", Rule::Value("--cache")),
    ("-flush", Rule::Flag("--flush")),
    ("-conserve", Rule::Flag("--conserve")),
    ("-catalog", Rule::Flag("--catalog")),
    ("-noconfig", Rule::Flag("--noconfig")),
    // PDF
    ("-a", Rule::Flag("--accessibility")),
    ("-pdfprofile", Rule::PdfProfile),
    ("-o", Rule::Password("--owner-password")),
    ("-u", Rule::Password("--user-password")),
    ("-noprint", Rule::Flag("--noprint")),
    ("-nocopy", Rule::Flag("--nocopy")),
    ("-noedit", Rule::Flag("--noedit")),
    ("-noannotations", Rule::Flag("--noannotations")),
    ("-nofillinforms", Rule::Flag("--nofillinforms")),
    ("-noaccesscontent", Rule::Flag("--noaccesscontent")),
    ("-noassembledoc", Rule::Flag("--noassembledoc")),
    ("-noprinthq", Rule::Flag("--noprinthq")),
];

/// Same test as Java's `isOption`: `-` alone is a file name.
fn is_option(arg: &OsStr) -> bool {
    arg.len() > 1 && arg.as_encoded_bytes().starts_with(b"-")
}

/// `--option=value`, which clap accepts for any value, including an empty one.
fn joined(option: &str, value: &OsStr) -> OsString {
    let mut arg = OsString::from(option);
    arg.push("=");
    arg.push(value);
    arg
}

/// Options that this program declares itself, as far as the translation needs
/// to know them.
struct NativeOptions(clap::Command);

impl NativeOptions {
    fn find_long(&self, name: &str) -> Option<&clap::Arg> {
        self.0.get_arguments().find(|a| {
            a.get_long() == Some(name)
                || a.get_all_aliases()
                    .is_some_and(|aliases| aliases.contains(&name))
        })
    }

    fn find_short(&self, name: char) -> Option<&clap::Arg> {
        self.0.get_arguments().find(|a| a.get_short() == Some(name))
    }

    /// How many words after the option belong to it.
    fn value_count(arg: &clap::Arg) -> usize {
        // The value is a part of the same word, if there is one.
        if arg.is_require_equals_set() {
            return 0;
        }
        match arg.get_action() {
            ArgAction::Set | ArgAction::Append => {
                arg.get_num_args().map_or(1, |range| range.max_values())
            }
            _ => 0,
        }
    }

    fn is_flag(&self, name: char) -> bool {
        self.find_short(name)
            .is_some_and(|arg| Self::value_count(arg) == 0)
    }
}

/// Rewrite the arguments (without the program name) for the clap parser.
///
/// Arguments of options are never looked at, so a title or an XSLT parameter
/// that happens to read `-pdf` stays what it is.
pub fn translate(args: Vec<OsString>) -> Result<Vec<OsString>, String> {
    // Built once, because clap adds --help itself only in `build`.
    let mut command = Cli::command();
    command.build();
    let native = NativeOptions(command);

    let only_argument = args.len() == 1;
    let mut out = Vec::with_capacity(args.len());
    // Java accepts repeated flags; clap does not.
    let mut flags = HashSet::new();
    let mut rest = args.into_iter().peekable();

    while let Some(arg) = rest.next() {
        if !is_option(&arg) {
            out.push(arg);
            continue;
        }
        if arg == "--" {
            out.push(arg);
            out.extend(rest);
            break;
        }

        let rule = APACHE_OPTIONS
            .iter()
            .find(|(name, _)| arg == OsStr::new(name))
            .map(|(_, rule)| *rule);
        let Some(rule) = rule else {
            let words = check_native(&arg, &native)?;
            out.push(arg);
            out.extend(rest.by_ref().take(words));
            continue;
        };

        let name = arg.to_string_lossy().into_owned();
        match rule {
            Rule::Flag(option) => push_flag(option, &mut flags, &mut out),
            Rule::Verbose if only_argument => out.push("--version".into()),
            Rule::Verbose => out.push("--verbose".into()),
            Rule::Value(option) => {
                let value = mandatory(&name, rest.next_if(|next| !is_option(next)))?;
                out.push(joined(option, &value));
            }
            Rule::Password(option) => {
                let value = rest.next_if(|next| !is_option(next)).unwrap_or_default();
                out.push(joined(option, &value));
            }
            Rule::Pair(option) => {
                let (Some(first), Some(second)) = (rest.next(), rest.next()) else {
                    return Err(format!("option '{name}' needs two values"));
                };
                out.extend([option.into(), first, second]);
            }
            Rule::PdfA1b => {
                let value = mandatory(&name, rest.next_if(|next| !is_option(next)))?;
                out.push(joined("--pdf", &value));
                push_flag("--pdfa", &mut flags, &mut out);
            }
            Rule::PdfProfile => {
                let value = mandatory(&name, rest.next_if(|next| !is_option(next)))?;
                match value.to_str() {
                    Some("PDF/A-1b") => push_flag("--pdfa", &mut flags, &mut out),
                    Some("PDF/A-1a") => push_flag("--pdfa=PDF/A-1a", &mut flags, &mut out),
                    Some("PDF/A-2a") => push_flag("--pdfa=PDF/A-2a", &mut flags, &mut out),
                    Some("PDF/A-3a") => push_flag("--pdfa=PDF/A-3a", &mut flags, &mut out),
                    Some("PDF/UA-1") => push_flag("--pdf-ua", &mut flags, &mut out),
                    Some("PDF/A-2b") => push_flag("--pdfa=PDF/A-2b", &mut flags, &mut out),
                    Some("PDF/A-2u") => push_flag("--pdfa=PDF/A-2u", &mut flags, &mut out),
                    Some("PDF/A-3b") => push_flag("--pdfa=PDF/A-3b", &mut flags, &mut out),
                    Some("PDF/A-3u") => push_flag("--pdfa=PDF/A-3u", &mut flags, &mut out),
                    _ => {
                        return Err(format!(
                            "PDF profile '{}' is not supported (supported: PDF/A-1a, PDF/A-1b, \
                             PDF/A-2a, PDF/A-2b, PDF/A-2u, PDF/A-3a, PDF/A-3b, PDF/A-3u and \
                             PDF/UA-1)",
                            value.to_string_lossy()
                        ))
                    }
                }
            }
            Rule::Unsupported(reason) => {
                return Err(format!(
                    "Apache FOP option '{name}' is not supported: {reason}"
                ))
            }
        }
    }
    Ok(out)
}

fn push_flag(option: &'static str, flags: &mut HashSet<&'static str>, out: &mut Vec<OsString>) {
    if flags.insert(option) {
        out.push(option.into());
    }
}

fn mandatory(name: &str, value: Option<OsString>) -> Result<OsString, String> {
    value.ok_or_else(|| format!("option '{name}' needs a value"))
}

/// Check an option that is not in the Apache table. Returns how many of the
/// following words are its values.
fn check_native(arg: &OsStr, native: &NativeOptions) -> Result<usize, String> {
    let text = arg.to_string_lossy();

    if let Some(long) = text.strip_prefix("--") {
        // Unknown names and `--name=value` need no values here; clap reports
        // the unknown ones, with a suggestion.
        return Ok(native.find_long(long).map_or(0, NativeOptions::value_count));
    }

    let word = text.trim_start_matches('-');
    let mut letters = word.chars();
    let first = letters.next().unwrap_or('-');
    let tail = letters.as_str();

    if tail.is_empty() {
        return Ok(native
            .find_short(first)
            .map_or(0, NativeOptions::value_count));
    }
    // -j8
    if first == 'j' && tail.chars().all(|c| c.is_ascii_digit()) {
        return Ok(0);
    }
    // -qv
    if word.chars().all(|c| native.is_flag(c)) {
        return Ok(0);
    }

    let mut message = format!("unknown option '{text}'");
    if native.find_long(word).is_some() {
        message.push_str(&format!("; did you mean '--{word}'?"));
    } else if native.find_short(first).is_some() && !native.is_flag(first) {
        message.push_str(&format!(
            "; to give '-{first}' the value '{tail}', put a space between them"
        ));
    }
    Err(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> Result<Vec<String>, String> {
        translate(args.iter().map(OsString::from).collect()).map(|args| {
            args.into_iter()
                .map(|a| a.into_string().expect("test arguments are UTF-8"))
                .collect()
        })
    }

    #[track_caller]
    fn check(args: &[&str], expected: &[&str]) {
        assert_eq!(run(args).expect("must translate"), expected);
    }

    #[test]
    fn table_targets_exist_and_agree_on_the_number_of_values() {
        let mut command = Cli::command();
        command.build();
        let native = NativeOptions(command);
        for (name, rule) in APACHE_OPTIONS {
            let (option, values) = match rule {
                Rule::Flag(o) => (*o, 0),
                Rule::Value(o) | Rule::Password(o) => (*o, 1),
                Rule::Pair(o) => (*o, 2),
                _ => continue,
            };
            let arg = native
                .find_long(option.trim_start_matches("--"))
                .unwrap_or_else(|| panic!("{name} maps to unknown {option}"));
            assert_eq!(NativeOptions::value_count(arg), values, "{name}");
        }
    }

    #[test]
    fn input_and_output_options() {
        check(
            &["-fo", "a.fo", "-pdf", "b.pdf"],
            &["--fo=a.fo", "--pdf=b.pdf"],
        );
        check(
            &[
                "-xml", "d.xml", "-xsl", "s.xsl", "-param", "n", "-v", "-svg", "-",
            ],
            &[
                "--xml=d.xml",
                "--xsl=s.xsl",
                "--param",
                "n",
                "-v",
                "--svg=-",
            ],
        );
        check(
            &["-fo", "a.fo", "-out", "image/png", "b.png"],
            &["--fo=a.fo", "--out", "image/png", "b.png"],
        );
        check(
            &[
                "-xml", "a.xml", "-xsl", "s.xsl", "-catalog", "-foout", "b.fo",
            ],
            &["--xml=a.xml", "--xsl=s.xsl", "--catalog", "--foout=b.fo"],
        );
        check(&["-c", "f.xconf", "-r"], &["--config=f.xconf", "--relaxed"]);
        check(&["-pdfa1b", "b.pdf"], &["--pdf=b.pdf", "--pdfa"]);
        check(&["-pdfprofile", "PDF/A-1b"], &["--pdfa"]);
        check(&["-pdfprofile", "PDF/A-3u"], &["--pdfa=PDF/A-3u"]);
        check(&["-pdfprofile", "PDF/A-1a"], &["--pdfa=PDF/A-1a"]);
        check(&["-pdfprofile", "PDF/UA-1"], &["--pdf-ua"]);
    }

    #[test]
    fn passwords_are_optional_as_in_java() {
        check(
            &["-o", "own", "-u", "usr", "-noprint"],
            &["--owner-password=own", "--user-password=usr", "--noprint"],
        );
        check(&["-o", "-noprint"], &["--owner-password=", "--noprint"]);
        check(&["-u"], &["--user-password="]);
    }

    #[test]
    fn repeated_flags_count_once() {
        check(
            &["-noprint", "-pdfa1b", "b.pdf", "-noprint", "-nocopy"],
            &["--noprint", "--pdf=b.pdf", "--pdfa", "--nocopy"],
        );
        check(
            &["-pdfprofile", "PDF/A-1b", "-pdfa1b", "b.pdf"],
            &["--pdfa", "--pdf=b.pdf"],
        );
    }

    #[test]
    fn version_and_verbose() {
        check(&["-v"], &["--version"]);
        check(&["-version"], &["--version"]);
        check(&["-v", "a.fo", "b.pdf"], &["--verbose", "a.fo", "b.pdf"]);
    }

    #[test]
    fn words_are_never_split_into_short_options() {
        for word in ["-out", "-output", "-conserver", "-foo", "-uid", "-stats"] {
            let error = run(&["a.fo", "b.pdf", word]).expect_err(word);
            assert!(error.contains(word), "{error}");
        }
        assert!(run(&["-stats"]).expect_err("").contains("--stats"));
        assert!(run(&["-osecret"]).expect_err("").contains("space"));
    }

    #[test]
    fn unsupported_java_options_say_so() {
        for word in [
            "-at", "-atin", "-if", "-ifin", "-imagein", "-tiff", "-rtf", "-afp", "-mif", "-awt",
            "-print", "-copies", "-x", "-l", "-s", "-nocs",
        ] {
            let error = run(&["-fo", "a.fo", word, "x"]).expect_err(word);
            assert!(
                error.starts_with(&format!("Apache FOP option '{word}' is not supported")),
                "{error}"
            );
        }
        for name in ["PDF/X-3:2003", "PDF/A-1u"] {
            let error = run(&["-pdfprofile", name]).expect_err("");
            assert!(error.contains(name), "{error}");
        }
    }

    #[test]
    fn a_missing_value_is_not_taken_from_the_next_option() {
        assert_eq!(
            run(&["-fo", "-pdf", "b.pdf"]).expect_err(""),
            "option '-fo' needs a value"
        );
        assert_eq!(
            run(&["-out", "image/png"]).expect_err(""),
            "option '-out' needs two values"
        );
    }

    #[test]
    fn native_options_and_their_values_pass_unchanged() {
        for args in [
            &["a.fo", "b.pdf", "--title", "-pdf"][..],
            &["--param", "-fo", "-xml", "a.fo"],
            &["-j", "4", "-j8", "-qh", "--stats"],
            &["--title=-pdf", "-", "-"],
            &["--catalog=c.xml", "--catalog", "a.fo"],
            &["--", "-fo", "-pdf"],
        ] {
            check(args, args);
        }
    }
}
