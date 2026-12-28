//! Runs the functions of `engine.py` against the module, as Python programs use it

#[path = "../../fop-fonts/tests/support/build_font.rs"]
#[allow(dead_code)]
mod build_font;

use build_font::FontBuilder;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyModule};
use std::ffi::CString;
use std::sync::Once;

/// Calls the function with a font of the family "Boxes", whose letters are boxes half
/// an em wide.
fn run(name: &str) {
    static MODULE: Once = Once::new();
    MODULE.call_once(|| {
        use fop::fop;
        pyo3::append_to_inittab!(fop);
    });
    let letters: String = (' '..='~').collect();
    let font = FontBuilder::new("Boxes").chars(&letters, 500).build();
    let result = Python::attach(|py| -> PyResult<()> {
        let source = CString::new(include_str!("engine.py"))?;
        let module = PyModule::from_code(py, &source, c"engine.py", c"engine_tests")?;
        let files = PyDict::new(py);
        for (name, text) in [
            ("README.md", include_str!("../README.md")),
            ("__init__.py", include_str!("../python/fop/__init__.py")),
            ("__init__.pyi", include_str!("../python/fop/__init__.pyi")),
        ] {
            files.set_item(name, text)?;
        }
        module.setattr("FILES", files)?;
        module.setattr("FONT", PyBytes::new(py, &font))?;
        module.getattr(name)?.call0()?;
        Ok(())
    });
    if let Err(error) = result {
        let trace = Python::attach(|py| error.traceback(py).and_then(|t| t.format().ok()));
        panic!("{}{error}", trace.unwrap_or_default());
    }
}

macro_rules! python_tests {
    ($($(#[$attribute:meta])* $name:ident),* $(,)?) => {
        $(#[test] $(#[$attribute])* fn $name() { run(stringify!($name)); })*

        #[test]
        fn every_python_test_runs() {
            let names: Vec<_> = include_str!("engine.py")
                .lines()
                .filter_map(|line| line.strip_prefix("def test_")?.split_once('('))
                .map(|(name, _)| format!("test_{name}"))
                .collect();
            assert_eq!(names, [$(stringify!($name)),*]);
        }
    };
}

python_tests! {
    test_font_bytes_are_in_the_pdf,
    test_font_files_and_directories,
    test_unusable_fonts,
    test_system_fonts,
    test_pictures_reach_the_engine,
    #[ignore = "the layout engine in use places no pictures; work unit S4-X replaces it"]
    test_a_picture_is_in_the_pdf,
    test_nothing_is_allowed_without_options,
    test_allow_and_base_url,
    test_resolver,
    test_events,
    test_an_event_can_stop_the_conversion,
    test_exceptions_of_callbacks,
    test_every_limit,
    test_wrong_limits,
    test_timeout,
    test_wrong_arguments,
    test_formats,
    test_encodings,
    test_convert_file,
    test_threads,
    test_converter_uses_the_same_steps,
    test_verbose,
    test_documentation,
    test_examples_of_the_readme,
}
