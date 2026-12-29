//! Error mapping from FopError to PyErr for Python

use pyo3::exceptions::PyRuntimeError;
use pyo3::PyErr;

/// Convert a FopError into a Python exception
pub fn fop_error_to_py(err: fop_types::FopError) -> PyErr {
    PyRuntimeError::new_err(err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fop_types::{FopError, Location};
    use pyo3::prelude::*;

    /// Whatever goes wrong is a `RuntimeError` with the message of the error.
    #[test]
    fn every_error_is_a_runtime_error_with_its_message() {
        let missing = || std::io::Error::new(std::io::ErrorKind::NotFound, "file not found");
        let errors: [fn() -> FopError; 4] = [
            || FopError::XmlError {
                message: "close tag missing".to_string(),
                location: Location::new(10, 5),
            },
            || FopError::Font("no table".to_string()),
            || FopError::Layout("no room".to_string()),
            || FopError::Generic("generic failure".to_string()),
        ];
        let io = [(FopError::from(missing()), FopError::from(missing()))];
        let pairs = errors.map(|error| (error(), error()));
        Python::attach(|py| {
            for (error, same) in pairs.into_iter().chain(io) {
                let raised = fop_error_to_py(error);
                assert!(raised.is_instance_of::<PyRuntimeError>(py));
                assert_eq!(raised.value(py).to_string(), same.to_string());
            }
        });
    }
}
