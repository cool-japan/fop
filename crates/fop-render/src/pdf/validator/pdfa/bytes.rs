//! Rules about the bytes of a file (part 1, 6.1.2 to 6.1.8; parts 2 and 3, 6.1.2 to 6.1.9)

use super::{Checker, Rule};
use crate::pdf::document::parse::SyntaxReader;
use crate::pdf::validator::file::Object;

fn is_line_end(byte: Option<&u8>) -> bool {
    matches!(byte, Some(b'\n' | b'\r'))
}

/// The bytes after one line end
fn after_line_end(bytes: &[u8]) -> Option<&[u8]> {
    [&b"\r\n"[..], b"\n", b"\r"]
        .into_iter()
        .find_map(|end| bytes.strip_prefix(end))
}

impl Checker<'_> {
    pub(super) fn check_bytes(&mut self, data: &[u8]) {
        self.check_header(data);
        if self.file.trailer.get("ID").is_none() {
            self.found.add(Rule::FileId, "the trailer has no /ID");
        }
        let after = data.rsplitn(2, |byte| *byte == b'F').next();
        if after.is_some_and(|after| !after.is_empty() && after_line_end(after) != Some(b"")) {
            self.found
                .add(Rule::End, "there is something after the last %%EOF");
        }
        self.check_tables(data);
        for (number, offset) in &self.file.offsets {
            if let Some(object) = self.file.objects.get(number) {
                self.check_object(data, *number, *offset, object);
            }
        }
    }

    fn check_header(&mut self, data: &[u8]) {
        let digit = data.get(7);
        let is_version = data.starts_with(b"%PDF-1.") && matches!(digit, Some(b'0'..=b'7'));
        let comment = data.get(8..).and_then(after_line_end);
        let is_binary = comment.is_some_and(|comment| {
            let bytes = comment.get(1..5).unwrap_or_default();
            comment.first() == Some(&b'%') && bytes.len() == 4 && bytes.iter().all(|b| *b > 127)
        });
        if !is_version || !is_binary {
            self.found.add(
                Rule::Header,
                "the file does not begin with %PDF-1. and a digit, and then a comment with four \
                 bytes above 127",
            );
        }
    }

    /// One line end after `xref`, and one space between the two numbers of a section
    fn check_tables(&mut self, data: &[u8]) {
        for table in &self.file.tables {
            let Some(rest) = data.get(*table + 4..).and_then(after_line_end) else {
                self.found
                    .add(Rule::Table, "xref does not end its line in the file");
                continue;
            };
            let end = rest.iter().position(|b| matches!(b, b'\n' | b'\r'));
            let line = &rest[..end.unwrap_or(rest.len())];
            let numbers: Vec<&[u8]> = line.split(|byte| *byte == b' ').collect();
            let is_number = |number: &&[u8]| {
                !number.is_empty() && number.iter().all(|byte| byte.is_ascii_digit())
            };
            if numbers.len() != 2 || !numbers.iter().all(is_number) {
                self.found.add(
                    Rule::Table,
                    "a section of the cross-reference table does not begin with two numbers and \
                     one space",
                );
            }
        }
    }

    fn check_object(&mut self, data: &[u8], number: u32, offset: usize, object: &Object) {
        let before = offset.checked_sub(1).and_then(|at| data.get(at));
        let header = data.get(offset..).unwrap_or_default();
        let line: Vec<&[u8]> = header.splitn(3, |byte| *byte == b' ').collect();
        let is_plain = matches!(line[..], [_, _, rest] if rest
            .strip_prefix(b"obj")
            .is_some_and(|rest| after_line_end(rest).is_some()));
        let mut reader = SyntaxReader::new(data, offset);
        if reader.object_header().and_then(|_| reader.value()).is_err() {
            return;
        }
        if reader.odd_strings() > 0 {
            let message =
                format!("object {number} has a string with an odd number of hexadecimal digits");
            self.found.add(Rule::HexString, message);
        }
        reader.skip_white();
        let mut end = reader.position();
        if let Object::Stream(stream) = object {
            // The loader has seen that the line of `stream` ends as it has to.
            let _ = (reader.take_keyword("stream"), reader.stream_line_end());
            let after = data.get(reader.position() + stream.data.len()..);
            let after = after.unwrap_or_default();
            let keyword = after_line_end(after).filter(|rest| rest.starts_with(b"endstream"));
            let Some(keyword) = keyword else {
                let message = format!("no line ends between the data and endstream of {number}");
                self.found.add(Rule::StreamLayout, message);
                return;
            };
            let mut reader = SyntaxReader::new(data, data.len() - keyword.len());
            reader.take_keyword("endstream");
            reader.skip_white();
            end = reader.position();
        }
        let is_closed = is_line_end(end.checked_sub(1).and_then(|at| data.get(at)))
            && is_line_end(data.get(end + b"endobj".len()));
        if !is_plain || !is_line_end(before) || !is_closed {
            let message = format!(
                "object {number} is not on lines of its own, or its numbers have more than one \
                 space between them"
            );
            self.found.add(Rule::ObjectLayout, message);
        }
    }
}
