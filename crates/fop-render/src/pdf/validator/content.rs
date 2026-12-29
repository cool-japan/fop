//! Checking content streams (ISO 32000-1, 7.8.2 and Annex A)

use super::file::PdfFile;
use crate::pdf::document::object::{PdfDict, PdfValue};
use crate::pdf::document::parse::{ContentItem, SyntaxReader};

/// Problems after which reading a content stream makes no sense
const MAX_PROBLEMS: usize = 20;

/// Number of operands of an operator, or `None` when it varies.
///
/// `Err` when there is no such operator.
pub(super) fn operand_count(operator: &str) -> Result<Option<usize>, ()> {
    Ok(Some(match operator {
        "q" | "Q" | "h" | "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "n" | "W"
        | "W*" | "BT" | "ET" | "T*" | "EMC" | "BX" | "EX" => 0,
        "w" | "J" | "j" | "M" | "ri" | "i" | "gs" | "Tc" | "Tw" | "Tz" | "TL" | "Tr" | "Ts"
        | "Tj" | "TJ" | "'" | "g" | "G" | "cs" | "CS" | "sh" | "Do" | "MP" | "BMC" => 1,
        "d" | "m" | "l" | "Td" | "TD" | "Tf" | "d0" | "DP" | "BDC" => 2,
        "rg" | "RG" | "\"" => 3,
        "v" | "y" | "re" | "k" | "K" => 4,
        "c" | "cm" | "Tm" | "d1" => 6,
        "sc" | "SC" | "scn" | "SCN" => return Ok(None),
        // An inline image; the parser has stepped over its data.
        "BI" | "EI" => return Ok(None),
        _ => return Err(()),
    }))
}

/// Check the operators of a page and the resources they name
pub(super) fn check(content: &[u8], file: &PdfFile, resources: &PdfDict) -> Vec<String> {
    let mut problems = Vec::new();
    let mut operands: Vec<PdfValue> = Vec::new();
    let mut states = 0usize;
    let mut in_text = false;
    let mut marked = 0usize;
    // Unknown operators are allowed between BX and EX.
    let mut compatibility = 0usize;
    let mut reader = SyntaxReader::new(content, 0);
    loop {
        if problems.len() >= MAX_PROBLEMS {
            return problems;
        }
        let operator = match reader.content_item() {
            Ok(Some(ContentItem::Operand(operand))) => {
                operands.push(operand);
                continue;
            }
            Ok(Some(ContentItem::Operator(operator))) => operator,
            Ok(None) => break,
            Err(error) => {
                problems.push(error.to_string());
                return problems;
            }
        };
        let used = std::mem::take(&mut operands);
        let problem = match operand_count(&operator) {
            Err(()) if compatibility > 0 => None,
            Err(()) => Some(format!("the operator {operator} does not exist")),
            Ok(Some(count)) if used.len() != count => Some(format!(
                "the operator {operator} has {} operands instead of {count}",
                used.len()
            )),
            Ok(_) => check_operands(&operator, &used, file, resources),
        };
        problems.extend(problem);

        let problem = match operator.as_str() {
            "q" => {
                states += 1;
                None
            }
            "Q" if states == 0 => Some("Q without q"),
            "Q" => {
                states -= 1;
                None
            }
            "BT" if in_text => Some("BT within a text object"),
            "BT" => {
                in_text = true;
                None
            }
            "ET" if !in_text => Some("ET without BT"),
            "ET" => {
                in_text = false;
                None
            }
            "Tj" | "TJ" | "'" | "\"" | "Td" | "TD" | "Tm" | "T*" if !in_text => {
                Some("text outside a text object")
            }
            "BMC" | "BDC" => {
                marked += 1;
                None
            }
            "EMC" if marked == 0 => Some("EMC without BMC or BDC"),
            "EMC" => {
                marked -= 1;
                None
            }
            "BX" => {
                compatibility += 1;
                None
            }
            "EX" => {
                compatibility = compatibility.saturating_sub(1);
                None
            }
            _ => None,
        };
        problems.extend(problem.map(str::to_string));
    }
    if !operands.is_empty() {
        problems.push("operands at the end have no operator".to_string());
    }
    if states > 0 {
        problems.push(format!("{states} q without Q"));
    }
    if in_text {
        problems.push("BT without ET".to_string());
    }
    if marked > 0 {
        problems.push("BMC or BDC without EMC".to_string());
    }
    problems
}

/// Check that a named resource exists and that numbers are where they have to be
fn check_operands(
    operator: &str,
    operands: &[PdfValue],
    file: &PdfFile,
    resources: &PdfDict,
) -> Option<String> {
    let first = operands.first();
    let (category, name) = match operator {
        "Tf" => ("Font", first),
        "Do" => ("XObject", first),
        "sh" => ("Shading", first),
        "gs" => ("ExtGState", first),
        "cs" | "CS" => {
            let device = first.and_then(PdfValue::as_name).is_some_and(|n| {
                matches!(n, "DeviceGray" | "DeviceRGB" | "DeviceCMYK" | "Pattern")
            });
            if device {
                return None;
            }
            ("ColorSpace", first)
        }
        "scn" | "SCN" => match operands.last() {
            Some(name @ PdfValue::Name(_)) => ("Pattern", Some(name)),
            _ => return None,
        },
        "BDC" | "DP" => match operands.get(1) {
            Some(name @ PdfValue::Name(_)) => ("Properties", Some(name)),
            _ => return None,
        },
        "Tj" | "'" => {
            let is_string = first.is_some_and(|value| value.as_bytes().is_some());
            return (!is_string).then(|| format!("the operand of {operator} is not a string"));
        }
        "TJ" => {
            let is_text = first.and_then(PdfValue::as_array).is_some_and(|items| {
                (items.iter()).all(|i| i.as_bytes().is_some() || i.as_number().is_some())
            });
            return (!is_text)
                .then(|| "the operand of TJ is not an array of strings and numbers".to_string());
        }
        "w" | "Tc" | "Tw" | "Tz" | "TL" | "Ts" | "g" | "G" | "m" | "l" | "Td" | "TD" | "rg"
        | "RG" | "v" | "y" | "re" | "k" | "K" | "c" | "cm" | "Tm" => {
            let numbers = operands.iter().all(|value| value.as_number().is_some());
            return (!numbers).then(|| format!("an operand of {operator} is not a number"));
        }
        _ => return None,
    };
    let Some(name) = name.and_then(PdfValue::as_name) else {
        return Some(format!("the operand of {operator} is not a name"));
    };
    let exists = file
        .dict(resources, category)
        .is_some_and(|entries| entries.get(name).is_some());
    (!exists).then(|| format!("the resource /{name} of the category /{category} does not exist"))
}
