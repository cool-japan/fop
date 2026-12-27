//! The part of TOML that expectation files use: comments, `[table]`,
//! `[[array-of-tables]]`, and keys with strings, numbers, booleans or arrays.
//! Anything else is an error, never silently skipped.

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Text(String),
    Number(f64),
    Bool(bool),
    Array(Vec<Value>),
}

/// One `[name]` or `[[name]]` section; the leading section has an empty name.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub name: String,
    pub repeated: bool,
    /// 1-based line of the header, for messages.
    pub line: usize,
    pub values: BTreeMap<String, Value>,
}

struct Parser<'a> {
    text: &'a str,
    pos: usize,
}

pub fn parse(text: &str) -> Result<Vec<Section>, String> {
    let mut parser = Parser { text, pos: 0 };
    let result = parser.document();
    result.map_err(|e| format!("line {}: {e}", parser.line()))
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.text[self.pos..]
    }

    fn line(&self) -> usize {
        self.text[..self.pos].matches('\n').count() + 1
    }

    fn eat(&mut self, token: &str) -> bool {
        let found = self.rest().starts_with(token);
        if found {
            self.pos += token.len();
        }
        found
    }

    fn expect(&mut self, token: &str) -> Result<(), String> {
        if self.eat(token) {
            Ok(())
        } else {
            Err(format!("expected {token:?}"))
        }
    }

    /// Skip blanks and comments, and line ends too if `lines` is set.
    fn skip(&mut self, lines: bool) {
        loop {
            let rest = self.rest();
            let c = rest.chars().next();
            match c {
                Some(' ' | '\t' | '\r') => self.pos += 1,
                Some('\n') if lines => self.pos += 1,
                Some('#') => self.pos += rest.find('\n').unwrap_or(rest.len()),
                _ => return,
            }
        }
    }

    fn end_of_line(&mut self) -> Result<(), String> {
        self.skip(false);
        if self.rest().is_empty() || self.eat("\n") {
            Ok(())
        } else {
            Err("unexpected text after the value".into())
        }
    }

    fn key(&mut self) -> Result<String, String> {
        let length = self
            .rest()
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(self.rest().len());
        if length == 0 {
            return Err("expected a key".into());
        }
        let key = self.rest()[..length].to_string();
        self.pos += length;
        Ok(key)
    }

    fn document(&mut self) -> Result<Vec<Section>, String> {
        let mut sections = vec![Section {
            name: String::new(),
            repeated: false,
            line: 1,
            values: BTreeMap::new(),
        }];
        loop {
            self.skip(true);
            if self.rest().is_empty() {
                return Ok(sections);
            }
            if self.eat("[") {
                let line = self.line();
                let repeated = self.eat("[");
                let name = self.key()?;
                self.expect(if repeated { "]]" } else { "]" })?;
                self.end_of_line()?;
                let clash = sections
                    .iter()
                    .any(|s| s.name == name && !(repeated && s.repeated));
                if clash {
                    return Err(format!("section {name:?} is defined twice"));
                }
                sections.push(Section {
                    name,
                    repeated,
                    line,
                    values: BTreeMap::new(),
                });
                continue;
            }
            let key = self.key()?;
            self.skip(false);
            self.expect("=")?;
            self.skip(false);
            let value = self.value()?;
            self.end_of_line()?;
            if let Some(section) = sections.last_mut() {
                if section.values.insert(key.clone(), value).is_some() {
                    return Err(format!("key {key:?} is defined twice"));
                }
            }
        }
    }

    fn value(&mut self) -> Result<Value, String> {
        if self.eat("\"\"\"") {
            // TOML drops a line end directly after the opening delimiter.
            self.eat("\n");
            return self.string("\"\"\"").map(Value::Text);
        }
        if self.eat("\"") {
            return self.string("\"").map(Value::Text);
        }
        if self.eat("[") {
            let mut items = Vec::new();
            loop {
                self.skip(true);
                if self.eat("]") {
                    return Ok(Value::Array(items));
                }
                items.push(self.value()?);
                self.skip(true);
                if !self.eat(",") {
                    self.expect("]")?;
                    return Ok(Value::Array(items));
                }
            }
        }
        let length = self
            .rest()
            .find(|c: char| c.is_whitespace() || ",]#".contains(c))
            .unwrap_or(self.rest().len());
        let token = &self.rest()[..length];
        let value = match token {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ if token.starts_with(|c: char| c.is_ascii_digit() || c == '-') => Value::Number(
                token
                    .parse()
                    .map_err(|_| format!("malformed number {token:?}"))?,
            ),
            _ => return Err(format!("unsupported value {token:?}")),
        };
        self.pos += length;
        Ok(value)
    }

    fn string(&mut self, delimiter: &str) -> Result<String, String> {
        let mut out = String::new();
        loop {
            if self.eat(delimiter) {
                return Ok(out);
            }
            let c = self.rest().chars().next().ok_or("unterminated string")?;
            self.pos += c.len_utf8();
            match c {
                '\n' if delimiter.len() == 1 => return Err("line end inside a string".into()),
                '\\' => {
                    let escape = self.rest().chars().next().ok_or("unterminated string")?;
                    self.pos += escape.len_utf8();
                    out.push(match escape {
                        '"' | '\\' => escape,
                        'n' => '\n',
                        't' => '\t',
                        other => return Err(format!("unsupported escape \\{other}")),
                    });
                }
                _ => out.push(c),
            }
        }
    }
}
