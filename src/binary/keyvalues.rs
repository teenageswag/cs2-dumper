//! Native Valve KeyValues (VDF) text parser for `items_game.txt` and `*.gameevents`.

use anyhow::{Result, bail};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KvValue {
    String(String),
    Object(Vec<(String, KvValue)>),
}

impl KvValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_obj(&self) -> Option<&[(String, KvValue)]> {
        match self {
            Self::Object(entries) => Some(entries.as_slice()),
            _ => None,
        }
    }

    /// Return the first child with matching key (case-insensitive).
    pub fn get(&self, key: &str) -> Option<&KvValue> {
        self.as_obj()?
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    }

    /// Return all children with matching key (case-insensitive) — needed because
    /// Valve KeyValues allows duplicate top-level blocks (e.g. multiple `"items"` blocks).
    pub fn get_all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a KvValue> {
        self.as_obj()
            .into_iter()
            .flatten()
            .filter(move |(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.get(key)?.as_str()
    }
}

/// Parse a Valve KeyValues (VDF) document into a root [`KvValue::Object`].
pub fn parse_keyvalues(input: &str) -> Result<KvValue> {
    let text = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut lex = Lexer::new(text);
    let mut root = Vec::new();

    while let Some(tok) = lex.next_token()? {
        match tok {
            Token::Str(key) => {
                // Skip optional conditional tags like `[$WIN32]`
                let next = match lex.next_token()? {
                    Some(Token::Str(s)) if s.starts_with('[') && s.ends_with(']') => {
                        lex.next_token()?
                    }
                    other => other,
                };
                match next {
                    Some(Token::LBrace) => {
                        let obj = parse_block(&mut lex)?;
                        root.push((key, KvValue::Object(obj)));
                    }
                    Some(Token::Str(val)) => {
                        root.push((key, KvValue::String(val)));
                    }
                    Some(Token::RBrace) => bail!("unexpected '}}' after root key '{}'", key),
                    None => break,
                }
            }
            Token::RBrace => break,
            Token::LBrace => {
                let obj = parse_block(&mut lex)?;
                root.push((String::new(), KvValue::Object(obj)));
            }
        }
    }

    Ok(KvValue::Object(root))
}

fn parse_block(lex: &mut Lexer<'_>) -> Result<Vec<(String, KvValue)>> {
    let mut entries = Vec::new();
    while let Some(tok) = lex.next_token()? {
        match tok {
            Token::RBrace => return Ok(entries),
            Token::Str(key) => {
                // Handle optional KeyValues conditional tags after a key
                let mut next = lex.next_token()?;
                if let Some(Token::Str(ref s)) = next
                    && s.starts_with('[')
                    && s.ends_with(']')
                {
                    next = lex.next_token()?;
                }
                match next {
                    Some(Token::LBrace) => {
                        let child = parse_block(lex)?;
                        entries.push((key, KvValue::Object(child)));
                    }
                    Some(Token::Str(val)) => {
                        // Consume optional trailing conditional tag `[!$X360]`
                        if lex.peek_is_bracket_cond() {
                            let _ = lex.next_token();
                        }
                        entries.push((key, KvValue::String(val)));
                    }
                    Some(Token::RBrace) => {
                        // Key with empty value immediately before closing brace
                        entries.push((key, KvValue::String(String::new())));
                        return Ok(entries);
                    }
                    None => return Ok(entries),
                }
            }
            Token::LBrace => {
                let child = parse_block(lex)?;
                entries.push((String::new(), KvValue::Object(child)));
            }
        }
    }
    Ok(entries)
}

#[derive(Debug)]
enum Token {
    LBrace,
    RBrace,
    Str(String),
}

struct Lexer<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Lexer<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            bytes: s.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws_and_comments(&mut self) {
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_whitespace() {
                self.pos += 1;
            } else if b == b'/' && self.bytes.get(self.pos + 1) == Some(&b'/') {
                self.pos += 2;
                while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
                    self.pos += 1;
                }
            } else if b == b'/' && self.bytes.get(self.pos + 1) == Some(&b'*') {
                self.pos += 2;
                while self.pos + 1 < self.bytes.len()
                    && !(self.bytes[self.pos] == b'*' && self.bytes[self.pos + 1] == b'/')
                {
                    self.pos += 1;
                }
                self.pos = (self.pos + 2).min(self.bytes.len());
            } else {
                break;
            }
        }
    }

    fn peek_is_bracket_cond(&mut self) -> bool {
        self.skip_ws_and_comments();
        self.bytes.get(self.pos) == Some(&b'[')
    }

    fn next_token(&mut self) -> Result<Option<Token>> {
        self.skip_ws_and_comments();
        if self.pos >= self.bytes.len() {
            return Ok(None);
        }
        let b = self.bytes[self.pos];
        match b {
            b'{' => {
                self.pos += 1;
                Ok(Some(Token::LBrace))
            }
            b'}' => {
                self.pos += 1;
                Ok(Some(Token::RBrace))
            }
            b'"' => {
                self.pos += 1;
                let mut out = Vec::new();
                while self.pos < self.bytes.len() {
                    let c = self.bytes[self.pos];
                    if c == b'\\' && self.pos + 1 < self.bytes.len() {
                        let next = self.bytes[self.pos + 1];
                        match next {
                            b'n' => out.push(b'\n'),
                            b't' => out.push(b'\t'),
                            b'"' => out.push(b'"'),
                            b'\\' => out.push(b'\\'),
                            other => {
                                out.push(b'\\');
                                out.push(other);
                            }
                        }
                        self.pos += 2;
                    } else if c == b'"' {
                        self.pos += 1;
                        break;
                    } else {
                        out.push(c);
                        self.pos += 1;
                    }
                }
                Ok(Some(Token::Str(String::from_utf8_lossy(&out).into_owned())))
            }
            _ => {
                let start = self.pos;
                while self.pos < self.bytes.len() {
                    let c = self.bytes[self.pos];
                    if c.is_ascii_whitespace() || matches!(c, b'{' | b'}' | b'"') {
                        break;
                    }
                    self.pos += 1;
                }
                let s = String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned();
                Ok(Some(Token::Str(s)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_items_game_snippet() {
        let src = r##"
// comment
"items_game"
{
    "items"
    {
        "7"
        {
            "name"      "weapon_ak47"
            "prefab"    "weapon_ak47_prefab"
        }
    }
    "paint_kits"
    {
        "44"
        {
            "name" "cu_ak47_cobra"
            "description_tag" "#PaintKit_cu_ak47_cobra_Tag"
        }
    }
}
"##;
        let root = parse_keyvalues(src).expect("parse kv");
        let ig = root.get("items_game").expect("items_game");
        let items = ig.get("items").expect("items");
        let ak = items.get("7").expect("ak47");
        assert_eq!(ak.get_str("name"), Some("weapon_ak47"));
        let pk = ig.get("paint_kits").and_then(|p| p.get("44")).expect("pk 44");
        assert_eq!(pk.get_str("name"), Some("cu_ak47_cobra"));
    }
}
