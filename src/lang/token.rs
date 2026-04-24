use crate::lang::common::SourceLocation;

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    Ident(String),
    NumberInt(i64),
    NumberFloat(f64),
    StringLit(String),
    Let,
    Const,
    Fn,
    If,
    Else,
    For,
    In,
    While,
    Break,
    Continue,
    Match,
    Return,
    Try,
    Catch,
    Enum,
    Struct,
    Unit,
    Use,
    Import,
    As,
    Extern,
    Asm,
    Eq,
    EqEq,
    Neq,
    Lt,
    Gt,
    Lte,
    Gte,
    Plus,
    Minus,
    Mul,
    Div,
    Mod,
    Pow,
    And,
    Or,
    Not,
    PlusPlus,
    MinusMinus,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Semi,
    Colon,
    Dot,
    Arrow,
    MatchArrow,
    NewlineLit,
    Eof,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub location: SourceLocation,
}

impl Token {
    pub fn new(kind: TokenKind, location: SourceLocation) -> Self {
        Self { kind, location }
    }

    pub fn same_variant(&self, other: &TokenKind) -> bool {
        core::mem::discriminant(&self.kind) == core::mem::discriminant(other)
    }
}
