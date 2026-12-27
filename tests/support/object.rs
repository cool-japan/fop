//! A small, strict reader for the object layer of a PDF file.
//!
//! It is written from ISO 32000-1 and shares no code with `fop-pdf-renderer`,
//! which is itself under test. Files are read through their cross-reference
//! table, so a wrong offset is an error rather than something to work around.

use std::collections::BTreeMap;

pub type Dict = BTreeMap<String, Object>;
pub type Result<T> = std::result::Result<T, String>;

/// Nesting limit for arrays, dictionaries and reference chains.
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub enum Object {
    Null,
    Bool(bool),
    Number(f64),
    Name(String),
    String(Vec<u8>),
    Array(Vec<Object>),
    Dict(Dict),
    Stream(Dict, Vec<u8>),
    Ref(u32),
    /// A content-stream operator or a structural keyword such as `endobj`.
    Keyword(String),
}

impl Object {
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Object::Number(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_name(&self) -> Option<&str> {
        match self {
            Object::Name(n) => Some(n),
            _ => None,
        }
    }

    pub fn as_string(&self) -> Option<&[u8]> {
        match self {
            Object::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Object]> {
        match self {
            Object::Array(a) => Some(a),
            _ => None,
        }
    }

    /// The dictionary of a dictionary or stream object.
    pub fn as_dict(&self) -> Option<&Dict> {
        match self {
            Object::Dict(d) | Object::Stream(d, _) => Some(d),
            _ => None,
        }
    }
}

fn is_space(b: u8) -> bool {
    matches!(b, 0 | b'\t' | b'\n' | 0x0C | b'\r' | b' ')
}

fn is_delimiter(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

fn hex(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

/// Tokenizer and object parser over a byte slice.
pub struct Lexer<'a> {
    pub data: &'a [u8],
    pub pos: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    fn starts_with(&self, prefix: &[u8]) -> bool {
        self.data
            .get(self.pos..)
            .is_some_and(|rest| rest.starts_with(prefix))
    }

    pub fn skip_space(&mut self) {
        while let Some(b) = self.peek() {
            if b == b'%' {
                while self.peek().is_some_and(|b| b != b'\n' && b != b'\r') {
                    self.pos += 1;
                }
            } else if is_space(b) {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    /// The next object or keyword; `None` at the end of the data.
    pub fn next(&mut self) -> Result<Option<Object>> {
        self.skip_space();
        if self.peek().is_none() {
            return Ok(None);
        }
        self.object(0).map(Some)
    }

    fn object(&mut self, depth: usize) -> Result<Object> {
        if depth > MAX_DEPTH {
            return Err("objects nested too deeply".into());
        }
        self.skip_space();
        let start = self.pos;
        let first = self.peek().ok_or("unexpected end of data")?;
        match first {
            b'(' => {
                self.pos += 1;
                self.literal_string().map(Object::String)
            }
            b'/' => {
                self.pos += 1;
                self.name().map(Object::Name)
            }
            b'[' => {
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_space();
                    if self.starts_with(b"]") {
                        self.pos += 1;
                        return Ok(Object::Array(items));
                    }
                    let item = self.object(depth + 1)?;
                    push_operand(&mut items, item)?;
                }
            }
            b'<' if self.starts_with(b"<<") => {
                self.pos += 2;
                self.dictionary(depth).map(Object::Dict)
            }
            b'<' => {
                self.pos += 1;
                self.hex_string().map(Object::String)
            }
            b']' | b'>' | b')' | b'{' | b'}' => Err(format!(
                "unexpected {:?} at offset {start}",
                char::from(first)
            )),
            _ => {
                while self
                    .peek()
                    .is_some_and(|b| !is_space(b) && !is_delimiter(b))
                {
                    self.pos += 1;
                }
                let token = String::from_utf8_lossy(&self.data[start..self.pos]).into_owned();
                let numeric = token
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.'));
                Ok(match token.as_str() {
                    "true" => Object::Bool(true),
                    "false" => Object::Bool(false),
                    "null" => Object::Null,
                    _ if numeric => Object::Number(
                        token
                            .parse()
                            .map_err(|_| format!("malformed number {token:?}"))?,
                    ),
                    _ => Object::Keyword(token),
                })
            }
        }
    }

    fn name(&mut self) -> Result<String> {
        let mut bytes = Vec::new();
        while let Some(b) = self.peek().filter(|&b| !is_space(b) && !is_delimiter(b)) {
            self.pos += 1;
            if b == b'#' {
                let high = self.peek().and_then(hex).ok_or("malformed #xx in a name")?;
                self.pos += 1;
                let low = self.peek().and_then(hex).ok_or("malformed #xx in a name")?;
                self.pos += 1;
                bytes.push(high << 4 | low);
            } else {
                bytes.push(b);
            }
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn dictionary(&mut self, depth: usize) -> Result<Dict> {
        let mut entries = Vec::new();
        loop {
            self.skip_space();
            if self.starts_with(b">>") {
                self.pos += 2;
                break;
            }
            let item = self.object(depth + 1)?;
            push_operand(&mut entries, item)?;
        }
        if entries.len() % 2 != 0 {
            return Err(format!("dictionary with an odd entry count: {entries:?}"));
        }
        let mut dict = Dict::new();
        let mut entries = entries.into_iter();
        while let (Some(key), Some(value)) = (entries.next(), entries.next()) {
            let Object::Name(key) = key else {
                return Err(format!("dictionary key is not a name: {key:?}"));
            };
            if dict.insert(key.clone(), value).is_some() {
                return Err(format!("duplicate dictionary key /{key}"));
            }
        }
        Ok(dict)
    }

    fn hex_string(&mut self) -> Result<Vec<u8>> {
        let mut digits = Vec::new();
        loop {
            let b = self.peek().ok_or("unterminated hex string")?;
            self.pos += 1;
            if b == b'>' {
                break;
            }
            if !is_space(b) {
                digits.push(hex(b).ok_or("invalid digit in a hex string")?);
            }
        }
        // ISO 32000-1, 7.3.4.3: a missing final digit is taken as 0.
        Ok(digits
            .chunks(2)
            .map(|pair| pair[0] << 4 | pair.get(1).copied().unwrap_or(0))
            .collect())
    }

    /// ISO 32000-1, 7.3.4.2; starts after the opening parenthesis.
    fn literal_string(&mut self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut depth = 1;
        loop {
            let b = self.peek().ok_or("unterminated string")?;
            self.pos += 1;
            match b {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(out);
                    }
                }
                b'\\' => {
                    let escaped = self.peek().ok_or("unterminated string")?;
                    self.pos += 1;
                    match escaped {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'\n' => {}
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'0'..=b'7' => {
                            let mut value = u32::from(escaped - b'0');
                            for _ in 0..2 {
                                let Some(d) = self.peek().filter(|b| (b'0'..=b'7').contains(b))
                                else {
                                    break;
                                };
                                value = value * 8 + u32::from(d - b'0');
                                self.pos += 1;
                            }
                            out.push((value & 0xFF) as u8);
                        }
                        other => out.push(other),
                    }
                    continue;
                }
                _ => {}
            }
            out.push(b);
        }
    }
}

/// Append `item`, folding `n g R` into a reference.
fn push_operand(items: &mut Vec<Object>, item: Object) -> Result<()> {
    if let Object::Keyword(word) = &item {
        let generation = items.pop();
        let number = items.pop();
        return match (word.as_str(), number, generation) {
            ("R", Some(Object::Number(n)), Some(Object::Number(_))) => {
                items.push(Object::Ref(n as u32));
                Ok(())
            }
            _ => Err(format!("unexpected keyword {word:?} inside an object")),
        };
    }
    items.push(item);
    Ok(())
}

pub fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

/// A page with its inheritable attributes resolved.
#[derive(Debug, Clone)]
pub struct PageObject {
    pub number: u32,
    pub dict: Dict,
    /// `[x0, y0, x1, y1]`, normalised.
    pub media_box: [f64; 4],
    pub resources: Dict,
}

/// A parsed PDF file.
pub struct Document {
    objects: BTreeMap<u32, Object>,
    pub trailer: Dict,
}

impl Document {
    pub fn load(data: &[u8]) -> Result<Self> {
        if !data.starts_with(b"%PDF-") {
            return Err("missing %PDF- header".into());
        }
        let marker = data
            .windows(9)
            .rposition(|w| w == b"startxref")
            .ok_or("missing startxref")?;
        let mut offset = match Lexer::new(data, marker + 9).next()? {
            Some(Object::Number(n)) => Some(n as usize),
            other => return Err(format!("malformed startxref: {other:?}")),
        };
        let mut offsets: BTreeMap<u32, Option<usize>> = BTreeMap::new();
        let mut trailer: Option<Dict> = None;
        let mut sections = 0;
        while let Some(at) = offset {
            sections += 1;
            if sections > 1000 {
                return Err("cyclic /Prev chain".into());
            }
            let dict = read_xref_section(data, at, &mut offsets)?;
            offset = dict
                .get("Prev")
                .and_then(Object::as_number)
                .map(|n| n as usize);
            trailer.get_or_insert(dict);
        }
        let trailer = trailer.ok_or("missing trailer")?;
        if trailer.contains_key("Encrypt") {
            return Err("the harness does not read encrypted files".into());
        }
        let in_use = offsets
            .into_iter()
            .filter_map(|(number, offset)| offset.map(|o| (number, o)))
            .collect::<BTreeMap<_, _>>();
        let mut objects = BTreeMap::new();
        for (&number, &at) in &in_use {
            let object = read_indirect(data, number, at, &in_use)
                .map_err(|e| format!("object {number}: {e}"))?;
            objects.insert(number, object);
        }
        Ok(Self { objects, trailer })
    }

    /// Follow references until a direct object is reached. A reference to an
    /// undefined object is null (ISO 32000-1, 7.3.10).
    pub fn resolve<'a>(&'a self, mut object: &'a Object) -> &'a Object {
        for _ in 0..MAX_DEPTH {
            match object {
                Object::Ref(number) => object = self.objects.get(number).unwrap_or(&Object::Null),
                _ => return object,
            }
        }
        &Object::Null
    }

    pub fn get<'a>(&'a self, dict: &'a Dict, key: &str) -> Option<&'a Object> {
        match self.resolve(dict.get(key)?) {
            Object::Null => None,
            object => Some(object),
        }
    }

    pub fn get_dict<'a>(&'a self, dict: &'a Dict, key: &str) -> Option<&'a Dict> {
        self.get(dict, key)?.as_dict()
    }

    pub fn numbers(&self, object: &Object) -> Option<Vec<f64>> {
        self.resolve(object)
            .as_array()?
            .iter()
            .map(|o| self.resolve(o).as_number())
            .collect()
    }

    /// The decoded data of a stream object.
    pub fn stream_data(&self, object: &Object) -> Result<Vec<u8>> {
        let Object::Stream(dict, raw) = self.resolve(object) else {
            return Err(format!("expected a stream, found {object:?}"));
        };
        let filters = match self.get(dict, "Filter") {
            None => Vec::new(),
            Some(Object::Array(filters)) => filters.iter().map(|f| self.resolve(f)).collect(),
            Some(filter) => vec![filter],
        };
        // One dictionary for a single filter, or an array parallel to the filters.
        let parameters: Vec<&Object> = match self.get(dict, "DecodeParms") {
            None => Vec::new(),
            Some(Object::Array(list)) => list.iter().map(|p| self.resolve(p)).collect(),
            Some(single) => vec![single],
        };
        let mut data = raw.clone();
        for (index, filter) in filters.into_iter().enumerate() {
            data = match filter.as_name() {
                Some("FlateDecode" | "Fl") => {
                    let predicted = parameters
                        .get(index)
                        .and_then(|p| p.as_dict())
                        .and_then(|p| self.get(p, "Predictor"))
                        .and_then(Object::as_number)
                        .is_some_and(|p| p > 1.0);
                    if predicted {
                        return Err("predictors are not supported by the harness".into());
                    }
                    super::flate::inflate_zlib(&data)?
                }
                Some("ASCIIHexDecode" | "AHx") => Lexer::new(&data, 0).hex_string()?,
                other => return Err(format!("unsupported stream filter {other:?}")),
            };
        }
        Ok(data)
    }

    pub fn catalog(&self) -> Result<&Dict> {
        self.get_dict(&self.trailer, "Root")
            .ok_or_else(|| "missing document catalog".into())
    }

    /// Pages in reading order.
    pub fn pages(&self) -> Result<Vec<PageObject>> {
        let root = self
            .catalog()?
            .get("Pages")
            .ok_or("the catalog lacks /Pages")?;
        let mut pages = Vec::new();
        self.collect_pages(root, &Dict::new(), 0, &mut pages)?;
        Ok(pages)
    }

    fn collect_pages(
        &self,
        node: &Object,
        inherited: &Dict,
        depth: usize,
        pages: &mut Vec<PageObject>,
    ) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err("page tree nested too deeply".into());
        }
        let dict = self
            .resolve(node)
            .as_dict()
            .ok_or_else(|| format!("page tree node {node:?} is not a dictionary"))?;
        let mut merged = inherited.clone();
        for key in ["MediaBox", "CropBox", "Resources", "Rotate"] {
            if let Some(value) = dict.get(key) {
                merged.insert(key.into(), value.clone());
            }
        }
        if let Some(kids) = self.get(dict, "Kids") {
            for kid in kids.as_array().ok_or("/Kids is not an array")? {
                self.collect_pages(kid, &merged, depth + 1, pages)?;
            }
            return Ok(());
        }
        let Object::Ref(number) = node else {
            return Err("page objects must be indirect".into());
        };
        let media_box = merged
            .get("MediaBox")
            .and_then(|b| self.numbers(b))
            .ok_or_else(|| format!("page object {number} lacks a /MediaBox"))?;
        let [x0, y0, x1, y1] = media_box[..] else {
            return Err(format!("malformed /MediaBox {media_box:?}"));
        };
        let resources = self
            .get_dict(&merged, "Resources")
            .cloned()
            .unwrap_or_default();
        let mut page_dict = dict.clone();
        page_dict.append(&mut merged);
        pages.push(PageObject {
            number: *number,
            dict: page_dict,
            media_box: [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)],
            resources,
        });
        Ok(())
    }

    /// The concatenated content streams of a page.
    pub fn page_content(&self, page: &PageObject) -> Result<Vec<u8>> {
        match self.get(&page.dict, "Contents") {
            None => Ok(Vec::new()),
            Some(Object::Array(parts)) => {
                let mut data = Vec::new();
                for part in parts {
                    data.extend(self.stream_data(part)?);
                    data.push(b'\n');
                }
                Ok(data)
            }
            Some(stream) => self.stream_data(stream),
        }
    }
}

fn read_xref_section(
    data: &[u8],
    at: usize,
    offsets: &mut BTreeMap<u32, Option<usize>>,
) -> Result<Dict> {
    let mut lexer = Lexer::new(data, at);
    if lexer.next()? != Some(Object::Keyword("xref".into())) {
        return Err(format!(
            "no cross-reference table at offset {at} (cross-reference streams are not supported)"
        ));
    }
    loop {
        let first = match lexer.next()? {
            Some(Object::Keyword(word)) if word == "trailer" => break,
            Some(Object::Number(n)) => n as u32,
            other => return Err(format!("malformed cross-reference table: {other:?}")),
        };
        let Some(Object::Number(count)) = lexer.next()? else {
            return Err("malformed cross-reference subsection".into());
        };
        for index in 0..count as u32 {
            let entry = (lexer.next()?, lexer.next()?, lexer.next()?);
            let (Some(Object::Number(offset)), Some(_), Some(Object::Keyword(kind))) = entry else {
                return Err("malformed cross-reference entry".into());
            };
            let offset = (kind == "n").then_some(offset as usize);
            // The newest section wins, and sections are read newest first.
            offsets.entry(first + index).or_insert(offset);
        }
    }
    match lexer.next()? {
        Some(Object::Dict(dict)) => Ok(dict),
        other => Err(format!("malformed trailer: {other:?}")),
    }
}

fn read_indirect(
    data: &[u8],
    number: u32,
    at: usize,
    in_use: &BTreeMap<u32, usize>,
) -> Result<Object> {
    let mut lexer = Lexer::new(data, at);
    let header = (lexer.next()?, lexer.next()?, lexer.next()?);
    let expected = Object::Number(f64::from(number));
    match header {
        (Some(n), Some(Object::Number(_)), Some(Object::Keyword(word)))
            if n == expected && word == "obj" => {}
        other => {
            return Err(format!(
                "the cross-reference offset {at} points to {other:?}"
            ))
        }
    }
    let object = lexer.next()?.ok_or("missing object body")?;
    if object == Object::Keyword("endobj".into()) {
        return Ok(Object::Null);
    }
    let end = lexer.next()?;
    let Object::Dict(dict) = object else {
        return match end {
            Some(Object::Keyword(word)) if word == "endobj" => Ok(object),
            other => Err(format!("expected endobj, found {other:?}")),
        };
    };
    match end {
        Some(Object::Keyword(word)) if word == "endobj" => return Ok(Object::Dict(dict)),
        Some(Object::Keyword(word)) if word == "stream" => {}
        other => return Err(format!("expected endobj, found {other:?}")),
    }
    // ISO 32000-1, 7.3.8.1: `stream` is followed by CRLF or LF.
    let start = match data.get(lexer.pos..) {
        Some([b'\r', b'\n', ..]) => lexer.pos + 2,
        Some([b'\n', ..]) => lexer.pos + 1,
        _ => return Err("`stream` is not followed by a line end".into()),
    };
    let length = match dict.get("Length") {
        Some(Object::Number(n)) => *n as usize,
        Some(Object::Ref(target)) => {
            let at = *in_use.get(target).ok_or("/Length refers to nothing")?;
            let mut lexer = Lexer::new(data, at);
            for _ in 0..3 {
                lexer.next()?;
            }
            lexer
                .next()?
                .and_then(|o| o.as_number())
                .ok_or("/Length is not a number")? as usize
        }
        other => return Err(format!("bad stream /Length {other:?}")),
    };
    let body = data
        .get(start..start.saturating_add(length))
        .ok_or("the stream runs past the end of the file")?;
    match Lexer::new(data, start + length).next()? {
        Some(Object::Keyword(word)) if word == "endstream" => {}
        other => return Err(format!("wrong stream /Length: {other:?} after the data")),
    }
    Ok(Object::Stream(dict, body.to_vec()))
}
