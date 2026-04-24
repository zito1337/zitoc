use crate::lang::common::SourceLocation;
use crate::lang::token::{Token, TokenKind};

pub struct Lexer {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    file_name: String,
}

impl Lexer {
    pub fn new(source: &str, file_name: impl Into<String>) -> Self {
        Self {
            chars: source.chars().collect(),
            pos: 0,
            line: 1,
            file_name: file_name.into(),
        }
    }

    fn current_location(&self) -> SourceLocation {
        SourceLocation::new(self.file_name.clone(), self.line)
    }

    fn advance(&mut self) {
        if self.peek() == '\n' {
            self.line += 1;
        }
        self.pos += 1;
    }

    fn peek(&self) -> char {
        self.chars.get(self.pos).copied().unwrap_or('\0')
    }

    fn peek_next(&self) -> char {
        self.chars.get(self.pos + 1).copied().unwrap_or('\0')
    }

    pub fn next_token(&mut self) -> Token {
        while self.pos < self.chars.len() {
            let location = self.current_location();
            match self.peek() {
                ' ' | '\t' | '\r' => self.advance(),
                '\n' => self.advance(),
                '/' if self.peek_next() == '/' => {
                    while self.peek() != '\n' && self.peek() != '\0' {
                        self.advance();
                    }
                }
                '/' if self.peek_next() == '*' => {
                    self.advance();
                    self.advance();
                    while !(self.peek() == '*' && self.peek_next() == '/') && self.peek() != '\0' {
                        self.advance();
                    }
                    if self.peek() != '\0' {
                        self.advance();
                        self.advance();
                    }
                }
                '\\' if self.peek_next() == 'n' => {
                    self.advance();
                    self.advance();
                    return Token::new(TokenKind::NewlineLit, location);
                }
                '0'..='9' => return self.read_number(),
                '"' => return self.read_string(),
                'a'..='z' | 'A'..='Z' | '_' => return self.read_ident_or_keyword(),
                '+' => {
                    self.advance();
                    if self.peek() == '+' {
                        self.advance();
                        return Token::new(TokenKind::PlusPlus, location);
                    }
                    return Token::new(TokenKind::Plus, location);
                }
                '-' => {
                    self.advance();
                    if self.peek() == '>' {
                        self.advance();
                        return Token::new(TokenKind::Arrow, location);
                    }
                    if self.peek() == '-' {
                        self.advance();
                        return Token::new(TokenKind::MinusMinus, location);
                    }
                    return Token::new(TokenKind::Minus, location);
                }
                '*' => {
                    self.advance();
                    if self.peek() == '*' {
                        self.advance();
                        return Token::new(TokenKind::Pow, location);
                    }
                    return Token::new(TokenKind::Mul, location);
                }
                '/' => {
                    self.advance();
                    return Token::new(TokenKind::Div, location);
                }
                '%' => {
                    self.advance();
                    return Token::new(TokenKind::Mod, location);
                }
                '=' => {
                    self.advance();
                    if self.peek() == '=' {
                        self.advance();
                        return Token::new(TokenKind::EqEq, location);
                    }
                    if self.peek() == '>' {
                        self.advance();
                        return Token::new(TokenKind::MatchArrow, location);
                    }
                    return Token::new(TokenKind::Eq, location);
                }
                '!' => {
                    self.advance();
                    if self.peek() == '=' {
                        self.advance();
                        return Token::new(TokenKind::Neq, location);
                    }
                    return Token::new(TokenKind::Not, location);
                }
                '<' => {
                    self.advance();
                    if self.peek() == '=' {
                        self.advance();
                        return Token::new(TokenKind::Lte, location);
                    }
                    return Token::new(TokenKind::Lt, location);
                }
                '>' => {
                    self.advance();
                    if self.peek() == '=' {
                        self.advance();
                        return Token::new(TokenKind::Gte, location);
                    }
                    return Token::new(TokenKind::Gt, location);
                }
                '&' => {
                    self.advance();
                    if self.peek() == '&' {
                        self.advance();
                        return Token::new(TokenKind::And, location);
                    }
                    self.fail(&location, "Expected &&");
                }
                '|' => {
                    self.advance();
                    if self.peek() == '|' {
                        self.advance();
                        return Token::new(TokenKind::Or, location);
                    }
                    self.fail(&location, "Expected ||");
                }
                '(' => {
                    self.advance();
                    return Token::new(TokenKind::LParen, location);
                }
                ')' => {
                    self.advance();
                    return Token::new(TokenKind::RParen, location);
                }
                '{' => {
                    self.advance();
                    return Token::new(TokenKind::LBrace, location);
                }
                '}' => {
                    self.advance();
                    return Token::new(TokenKind::RBrace, location);
                }
                '[' => {
                    self.advance();
                    return Token::new(TokenKind::LBracket, location);
                }
                ']' => {
                    self.advance();
                    return Token::new(TokenKind::RBracket, location);
                }
                ',' => {
                    self.advance();
                    return Token::new(TokenKind::Comma, location);
                }
                ';' => {
                    self.advance();
                    return Token::new(TokenKind::Semi, location);
                }
                ':' => {
                    self.advance();
                    return Token::new(TokenKind::Colon, location);
                }
                '.' => {
                    self.advance();
                    return Token::new(TokenKind::Dot, location);
                }
                other => self.fail(&location, &format!("Unknown character '{other}'")),
            }
        }

        Token::new(TokenKind::Eof, self.current_location())
    }

    fn read_number(&mut self) -> Token {
        let location = self.current_location();
        let mut raw = String::new();
        let mut is_float = false;
        while self.peek().is_ascii_digit() || self.peek() == '.' {
            if self.peek() == '.' {
                if is_float {
                    break;
                }
                is_float = true;
            }
            raw.push(self.peek());
            self.advance();
        }
        if is_float {
            Token::new(TokenKind::NumberFloat(raw.parse().unwrap_or(0.0)), location)
        } else {
            Token::new(TokenKind::NumberInt(raw.parse().unwrap_or(0)), location)
        }
    }

    fn read_string(&mut self) -> Token {
        let location = self.current_location();
        self.advance();

        let mut value = String::new();
        while self.peek() != '\0' {
            match self.peek() {
                '"' => {
                    self.advance();
                    return Token::new(TokenKind::StringLit(value), location);
                }
                '\\' => {
                    self.advance();
                    match self.peek() {
                        '"' => value.push('"'),
                        '\\' => value.push('\\'),
                        'n' => value.push('\n'),
                        't' => value.push('\t'),
                        other => value.push(other),
                    }
                    if self.peek() != '\0' {
                        self.advance();
                    }
                }
                ch => {
                    value.push(ch);
                    self.advance();
                }
            }
        }

        self.fail(&location, "Unterminated string literal");
    }

    fn read_ident_or_keyword(&mut self) -> Token {
        let location = self.current_location();
        let mut value = String::new();
        while self.peek().is_ascii_alphanumeric() || self.peek() == '_' {
            value.push(self.peek());
            self.advance();
        }

        let kind = match value.as_str() {
            "let" => TokenKind::Let,
            "const" => TokenKind::Const,
            "fn" => TokenKind::Fn,
            "if" => TokenKind::If,
            "else" => TokenKind::Else,
            "for" => TokenKind::For,
            "in" => TokenKind::In,
            "while" => TokenKind::While,
            "break" => TokenKind::Break,
            "continue" => TokenKind::Continue,
            "match" => TokenKind::Match,
            "return" => TokenKind::Return,
            "try" => TokenKind::Try,
            "catch" => TokenKind::Catch,
            "enum" => TokenKind::Enum,
            "struct" => TokenKind::Struct,
            "unit" => TokenKind::Unit,
            "use" => TokenKind::Use,
            "import" => TokenKind::Import,
            "as" => TokenKind::As,
            "extern" => TokenKind::Extern,
            "asm" => TokenKind::Asm,
            _ => TokenKind::Ident(value),
        };

        Token::new(kind, location)
    }

    fn fail(&self, location: &SourceLocation, message: &str) -> ! {
        eprintln!("[Zito Lexer Error] at {}: {}", location.display(), message);
        std::process::exit(1);
    }
}
