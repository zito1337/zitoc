use std::fs;
use std::path::{Path, PathBuf};

use crate::lang::ast::{
    BinaryOp, Expr, ExprKind, ExternFunctionDecl, Function, FunctionParam, Stmt, StmtKind, UnaryOp,
};
use crate::lang::common::SourceLocation;
use crate::lang::lexer::Lexer;
use crate::lang::token::{Token, TokenKind};
use crate::lang::types::{
    EnumTemplate, EnumVariantTemplate, FloatWidth, IntWidth, Literal, StringWidth, StructField,
    StructTemplate, ZType,
};

pub struct Parser {
    lexer: Lexer,
    current: Token,
    next: Token,
    file_name: String,
    temp_counter: usize,
}

impl Parser {
    pub fn from_source(source: &str, file_name: impl Into<String>) -> Self {
        let file_name = file_name.into();
        let mut lexer = Lexer::new(source, file_name.clone());
        let current = lexer.next_token();
        let next = lexer.next_token();
        Self {
            lexer,
            current,
            next,
            file_name,
            temp_counter: 0,
        }
    }

    pub fn parse(&mut self) -> Vec<Stmt> {
        let mut statements = Vec::new();
        while !self.check(&TokenKind::Eof) {
            statements.push(self.parse_stmt());
        }
        statements
    }

    fn error(&self, message: &str) -> ! {
        eprintln!(
            "[Zito Compile Error] at {}: {}",
            self.current.location.display(),
            message
        );
        std::process::exit(1);
    }

    fn advance(&mut self) {
        self.current = std::mem::replace(&mut self.next, self.lexer.next_token());
    }

    fn check(&self, expected: &TokenKind) -> bool {
        self.current.same_variant(expected)
    }

    fn check_next(&self, expected: &TokenKind) -> bool {
        self.next.same_variant(expected)
    }

    fn consume(&mut self, expected: TokenKind) -> Token {
        if self.check(&expected) {
            let token = self.current.clone();
            self.advance();
            token
        } else {
            self.error(&format!(
                "Expected {:?}, found {:?}",
                expected, self.current.kind
            ));
        }
    }

    fn current_location(&self) -> SourceLocation {
        self.current.location.clone()
    }

    fn normalize_path(path: &Path) -> String {
        path.to_string_lossy().replace('\\', "/")
    }

    fn parse_file(&self, path: PathBuf) -> Vec<Stmt> {
        let display_path = Self::normalize_path(&path);
        let source = fs::read_to_string(&path).unwrap_or_else(|_| {
            eprintln!("[Zito Compile Error] Cannot read '{}'", display_path);
            std::process::exit(1);
        });
        let mut parser = Parser::from_source(&source, display_path);
        parser.parse()
    }

    fn resolve_import_path(&self, raw_path: &str) -> PathBuf {
        let raw = Path::new(raw_path);
        if raw.is_absolute() {
            return raw.to_path_buf();
        }
        let current = Path::new(&self.file_name);
        let base = current.parent().unwrap_or_else(|| Path::new(""));
        base.join(raw)
    }

    fn resolve_use_path(&self, raw_path: &str) -> PathBuf {
        let raw = Path::new(raw_path);
        if raw.is_absolute() {
            return raw.to_path_buf();
        }

        if raw.starts_with("lib") {
            let current = Path::new(&self.file_name);
            if let Some(parent) = current.parent() {
                let candidate = parent.join(raw);
                if candidate.exists() {
                    return candidate;
                }
            }
            return raw.to_path_buf();
        }

        let current = Path::new(&self.file_name);
        for ancestor in current.ancestors().skip(1) {
            let candidate = ancestor.join("lib").join(raw);
            if candidate.exists() {
                return candidate;
            }
        }

        if let Some(parent) = current.parent().and_then(|dir| dir.parent()) {
            return parent.join("lib").join(raw);
        }

        Path::new("lib").join(raw)
    }

    fn make_temp_name(&mut self, prefix: &str) -> String {
        let name = format!("__zito_{prefix}_{}", self.temp_counter);
        self.temp_counter += 1;
        name
    }

    fn literal_expr(&self, literal: Literal, location: SourceLocation) -> Expr {
        Expr::new(ExprKind::Literal(literal), location)
    }

    fn var_expr(&self, name: impl Into<String>, location: SourceLocation) -> Expr {
        Expr::new(ExprKind::Var(name.into()), location)
    }

    fn block_stmt(&self, statements: Vec<Stmt>, location: SourceLocation) -> Stmt {
        Stmt::new(StmtKind::Block(statements), location)
    }

    fn is_type_keyword(name: &str) -> bool {
        matches!(
            name,
            "null"
                | "bool"
                | "ptr"
                | "void"
                | "int"
                | "shortint"
                | "longint"
                | "float"
                | "shortfloat"
                | "longfloat"
                | "string"
                | "shortstring"
                | "longstring"
                | "dict"
                | "any"
        ) || name.chars().next().is_some_and(char::is_uppercase)
    }

    fn is_decl_start(&self) -> bool {
        match &self.current.kind {
            TokenKind::Ident(name) if Self::is_type_keyword(name) => {
                self.check_next(&TokenKind::Ident(String::new()))
                    || self.check_next(&TokenKind::LBracket)
                    || self.check_next(&TokenKind::Lt)
            }
            _ => false,
        }
    }

    fn sanitize_unit_name(name: &str) -> String {
        let sanitized = name
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || ch == '_' {
                    ch
                } else {
                    '_'
                }
            })
            .collect::<String>();
        if sanitized.is_empty() {
            "unit".to_string()
        } else {
            sanitized
        }
    }

    fn unit_name_from_path(path: &Path) -> String {
        let stem = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("unit");
        Self::sanitize_unit_name(stem)
    }

    fn parse_type(&mut self) -> ZType {
        let base_name = match self.current.kind.clone() {
            TokenKind::Ident(name) => {
                self.advance();
                name
            }
            _ => return ZType::Void,
        };

        let mut base = match base_name.as_str() {
            "null" => ZType::Null,
            "bool" => ZType::Bool,
            "ptr" => ZType::Ptr,
            "void" => ZType::Void,
            "shortint" => ZType::Int(IntWidth::Short),
            "int" => ZType::Int(IntWidth::Standard),
            "longint" => ZType::Int(IntWidth::Long),
            "shortfloat" => ZType::Float(FloatWidth::Short),
            "float" => ZType::Float(FloatWidth::Standard),
            "longfloat" => ZType::Float(FloatWidth::Long),
            "shortstring" => ZType::String(StringWidth::Short),
            "string" => ZType::String(StringWidth::Standard),
            "longstring" => ZType::String(StringWidth::Long),
            "any" => ZType::Any,
            "dict" => {
                let mut key_type = ZType::Any;
                let mut value_type = ZType::Any;
                if self.check(&TokenKind::Lt) {
                    self.advance();
                    key_type = self.parse_type();
                    self.consume(TokenKind::Comma);
                    value_type = self.parse_type();
                    self.consume(TokenKind::Gt);
                }
                ZType::Dict(Box::new(key_type), Box::new(value_type))
            }
            _ => ZType::Named(base_name),
        };

        while self.check(&TokenKind::LBracket) {
            self.advance();
            self.consume(TokenKind::RBracket);
            base = ZType::Array(Box::new(base));
        }

        base
    }

    fn parse_stmt(&mut self) -> Stmt {
        let location = self.current_location();
        match self.current.kind.clone() {
            TokenKind::Import => self.parse_import_stmt(location),
            TokenKind::Use => self.parse_use_stmt(location),
            TokenKind::Extern => self.parse_extern_decl(location),
            TokenKind::Asm => self.parse_inline_asm_stmt(location),
            TokenKind::Enum => self.parse_enum_decl(location),
            TokenKind::Struct => self.parse_struct_decl(location),
            TokenKind::Unit => self.parse_unit_decl(location),
            TokenKind::Try => self.parse_try_catch(location),
            TokenKind::Fn => self.parse_func_decl(location),
            TokenKind::Match => self.parse_match_stmt(location),
            TokenKind::Const => {
                self.advance();
                if matches!(self.current.kind, TokenKind::Ident(_)) && self.is_decl_start() {
                    self.parse_typed_decl(location, false)
                } else {
                    self.parse_let_like_decl(location, false)
                }
            }
            TokenKind::Let => {
                self.advance();
                self.parse_let_like_decl(location, true)
            }
            TokenKind::Ident(_) if self.is_decl_start() => self.parse_typed_decl(location, true),
            TokenKind::If => self.parse_if_stmt(location),
            TokenKind::For => self.parse_for_stmt(location),
            TokenKind::While => self.parse_while_stmt(location),
            TokenKind::Break => {
                self.advance();
                self.consume(TokenKind::Semi);
                Stmt::new(StmtKind::Break, location)
            }
            TokenKind::Continue => {
                self.advance();
                self.consume(TokenKind::Semi);
                Stmt::new(StmtKind::Continue, location)
            }
            TokenKind::Return => self.parse_return_stmt(location),
            TokenKind::LBrace => {
                let block = self.parse_block();
                self.block_stmt(block, location)
            }
            _ => self.parse_expr_or_assign_stmt(location),
        }
    }

    fn parse_import_stmt(&mut self, location: SourceLocation) -> Stmt {
        self.advance();
        let raw_path = match self.current.kind.clone() {
            TokenKind::StringLit(path) => {
                self.advance();
                path
            }
            _ => self.error("Expected import path string"),
        };
        let alias = if self.check(&TokenKind::As) {
            self.advance();
            match self.current.kind.clone() {
                TokenKind::Ident(name) => {
                    self.advance();
                    Some(name)
                }
                _ => self.error("Expected import alias"),
            }
        } else {
            None
        };

        let resolved = self.resolve_import_path(&raw_path);
        let statements = self.parse_file(resolved.clone());
        let expose_members = alias.is_none();
        let unit_name = alias.unwrap_or_else(|| Self::unit_name_from_path(&resolved));
        Stmt::new(
            StmtKind::UnitDecl {
                name: unit_name,
                body: statements,
                expose_members,
            },
            location,
        )
    }

    fn parse_use_stmt(&mut self, location: SourceLocation) -> Stmt {
        self.advance();
        self.consume(TokenKind::Lt);
        let mut path = String::new();
        while !self.check(&TokenKind::Gt) && !self.check(&TokenKind::Eof) {
            match &self.current.kind {
                TokenKind::Ident(value) => path.push_str(value),
                TokenKind::Dot => path.push('.'),
                TokenKind::Minus => path.push('-'),
                TokenKind::Div => path.push('/'),
                _ => {}
            }
            self.advance();
        }
        self.consume(TokenKind::Gt);
        let alias = if self.check(&TokenKind::As) {
            self.advance();
            match self.current.kind.clone() {
                TokenKind::Ident(name) => {
                    self.advance();
                    Some(name)
                }
                _ => self.error("Expected unit alias"),
            }
        } else {
            None
        };

        let resolved = self.resolve_use_path(&path);
        let statements = self.parse_file(resolved.clone());
        let expose_members = alias.is_none();
        let unit_name = alias.unwrap_or_else(|| Self::unit_name_from_path(&resolved));
        Stmt::new(
            StmtKind::UnitDecl {
                name: unit_name,
                body: statements,
                expose_members,
            },
            location,
        )
    }

    fn parse_extern_decl(&mut self, location: SourceLocation) -> Stmt {
        self.advance();
        let lib = match self.current.kind.clone() {
            TokenKind::StringLit(name) => {
                self.advance();
                name
            }
            _ => self.error("Expected library name"),
        };
        self.consume(TokenKind::LBrace);

        let mut functions = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.check(&TokenKind::Eof) {
            self.consume(TokenKind::Fn);
            let original_name = match self.current.kind.clone() {
                TokenKind::Ident(name) => {
                    self.advance();
                    name
                }
                _ => self.error("Expected extern function name"),
            };
            self.consume(TokenKind::LParen);
            let mut params = Vec::new();
            while !self.check(&TokenKind::RParen) && !self.check(&TokenKind::Eof) {
                let param_ty = self.parse_type();
                if matches!(self.current.kind, TokenKind::Ident(_)) {
                    self.advance();
                }
                params.push(param_ty);
                if self.check(&TokenKind::Comma) {
                    self.advance();
                }
            }
            self.consume(TokenKind::RParen);

            let mut return_type = ZType::long_int();
            if self.check(&TokenKind::Arrow) {
                self.advance();
                return_type = self.parse_type();
            }

            let mut alias = original_name.clone();
            if self.check(&TokenKind::As) {
                self.advance();
                alias = match self.current.kind.clone() {
                    TokenKind::Ident(name) => {
                        self.advance();
                        name
                    }
                    _ => self.error("Expected extern alias"),
                };
            }

            self.consume(TokenKind::Semi);
            functions.push(ExternFunctionDecl {
                original_name,
                alias,
                params,
                return_type,
            });
        }

        self.consume(TokenKind::RBrace);
        Stmt::new(StmtKind::ExternDecl { lib, functions }, location)
    }

    fn parse_inline_asm_stmt(&mut self, location: SourceLocation) -> Stmt {
        self.advance();
        self.consume(TokenKind::LParen);
        let code = match self.current.kind.clone() {
            TokenKind::StringLit(value) => {
                self.advance();
                value
            }
            _ => self.error("Expected asm source string"),
        };
        self.consume(TokenKind::RParen);
        self.consume(TokenKind::Semi);
        Stmt::new(StmtKind::InlineAsm { code }, location)
    }

    fn parse_enum_decl(&mut self, location: SourceLocation) -> Stmt {
        self.advance();
        let name = match self.current.kind.clone() {
            TokenKind::Ident(name) => {
                self.advance();
                name
            }
            _ => self.error("Expected enum name"),
        };
        self.consume(TokenKind::LBrace);

        let mut variants = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.check(&TokenKind::Eof) {
            match self.current.kind.clone() {
                TokenKind::Ident(variant) => {
                    self.advance();
                    let mut fields = Vec::new();
                    if self.check(&TokenKind::LParen) {
                        self.advance();
                        while !self.check(&TokenKind::RParen) && !self.check(&TokenKind::Eof) {
                            let field_ty = self.parse_type();
                            if matches!(self.current.kind, TokenKind::Ident(_)) {
                                self.advance();
                            }
                            fields.push(field_ty);
                            if self.check(&TokenKind::Comma) {
                                self.advance();
                            }
                        }
                        self.consume(TokenKind::RParen);
                    }
                    variants.push(EnumVariantTemplate {
                        name: variant,
                        fields,
                    });
                }
                _ => self.error("Expected enum variant"),
            }
            if self.check(&TokenKind::Comma) {
                self.advance();
            }
        }

        self.consume(TokenKind::RBrace);
        Stmt::new(
            StmtKind::EnumDecl(EnumTemplate { name, variants }),
            location,
        )
    }

    fn parse_unit_decl(&mut self, location: SourceLocation) -> Stmt {
        self.advance();
        let name = match self.current.kind.clone() {
            TokenKind::Ident(name) => {
                self.advance();
                name
            }
            _ => self.error("Expected unit name"),
        };
        let body = self.parse_block();
        Stmt::new(
            StmtKind::UnitDecl {
                name,
                body,
                expose_members: false,
            },
            location,
        )
    }

    fn parse_struct_decl(&mut self, location: SourceLocation) -> Stmt {
        self.advance();
        let name = match self.current.kind.clone() {
            TokenKind::Ident(name) => {
                self.advance();
                name
            }
            _ => self.error("Expected struct name"),
        };
        self.consume(TokenKind::LBrace);

        let mut fields = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.check(&TokenKind::Eof) {
            let ty = self.parse_type();
            let field_name = match self.current.kind.clone() {
                TokenKind::Ident(name) => {
                    self.advance();
                    name
                }
                _ => self.error("Expected field name"),
            };
            self.consume(TokenKind::Semi);
            fields.push(StructField {
                name: field_name,
                ty,
            });
        }

        self.consume(TokenKind::RBrace);
        Stmt::new(
            StmtKind::StructDecl(StructTemplate { name, fields }),
            location,
        )
    }

    fn parse_try_catch(&mut self, location: SourceLocation) -> Stmt {
        self.advance();
        let try_body = self.parse_block();
        let try_block = Box::new(self.block_stmt(try_body, location.clone()));
        self.consume(TokenKind::Catch);
        self.consume(TokenKind::LParen);
        let err_var = match self.current.kind.clone() {
            TokenKind::Ident(name) => {
                self.advance();
                name
            }
            _ => "err".to_string(),
        };
        self.consume(TokenKind::RParen);
        let catch_location = self.current_location();
        let catch_body = self.parse_block();
        let catch_block = Box::new(self.block_stmt(catch_body, catch_location));
        Stmt::new(
            StmtKind::TryCatch {
                try_block,
                err_var,
                catch_block,
            },
            location,
        )
    }

    fn parse_func_decl(&mut self, location: SourceLocation) -> Stmt {
        self.advance();
        let name = match self.current.kind.clone() {
            TokenKind::Ident(name) => {
                self.advance();
                name
            }
            _ => self.error("Expected function name"),
        };
        self.consume(TokenKind::LParen);

        let mut params = Vec::new();
        while !self.check(&TokenKind::RParen) {
            let ty = self.parse_type();
            let param_name = match self.current.kind.clone() {
                TokenKind::Ident(name) => {
                    self.advance();
                    name
                }
                _ => self.error("Expected parameter name"),
            };
            params.push(FunctionParam {
                name: param_name,
                ty,
            });
            if self.check(&TokenKind::Comma) {
                self.advance();
            }
        }

        self.consume(TokenKind::RParen);
        let mut return_type = ZType::Void;
        if self.check(&TokenKind::Arrow) {
            self.advance();
            return_type = self.parse_type();
        }

        let body = self.parse_block();
        let function = Function {
            name,
            params,
            return_type,
            body,
            location: location.clone(),
        };
        Stmt::new(StmtKind::FuncDecl(function), location)
    }

    fn parse_match_stmt(&mut self, location: SourceLocation) -> Stmt {
        self.advance();
        self.consume(TokenKind::LParen);
        let subject = self.parse_expr();
        self.consume(TokenKind::RParen);
        self.consume(TokenKind::LBrace);

        let mut branches = Vec::new();
        let mut default_branch = None;
        while !self.check(&TokenKind::RBrace) && !self.check(&TokenKind::Eof) {
            if let TokenKind::Ident(ident) = self.current.kind.clone() {
                if ident == "_" {
                    self.advance();
                    self.consume(TokenKind::MatchArrow);
                    default_branch = Some(Box::new(self.parse_stmt()));
                    continue;
                }
            }
            let branch_value = self.parse_expr();
            self.consume(TokenKind::MatchArrow);
            let branch_stmt = self.parse_stmt();
            branches.push((branch_value, Box::new(branch_stmt)));
        }

        self.consume(TokenKind::RBrace);
        Stmt::new(
            StmtKind::Match {
                subject,
                branches,
                default_branch,
            },
            location,
        )
    }

    fn parse_typed_decl(&mut self, location: SourceLocation, mutable: bool) -> Stmt {
        let ty = self.parse_type();
        let name = match self.current.kind.clone() {
            TokenKind::Ident(name) => {
                self.advance();
                name
            }
            _ => self.error("Expected variable name"),
        };
        let mut init = None;
        if self.check(&TokenKind::Eq) {
            self.advance();
            init = Some(self.parse_expr());
        }
        self.consume(TokenKind::Semi);
        Stmt::new(
            StmtKind::VarDecl {
                name,
                ty,
                init,
                mutable,
            },
            location,
        )
    }

    fn parse_let_like_decl(&mut self, location: SourceLocation, mutable: bool) -> Stmt {
        let name = match self.current.kind.clone() {
            TokenKind::Ident(name) => {
                self.advance();
                name
            }
            _ => self.error("Expected variable name"),
        };
        let mut init = None;
        if self.check(&TokenKind::Eq) {
            self.advance();
            init = Some(self.parse_expr());
        }
        self.consume(TokenKind::Semi);
        Stmt::new(
            StmtKind::VarDecl {
                name,
                ty: ZType::Any,
                init,
                mutable,
            },
            location,
        )
    }

    fn parse_if_stmt(&mut self, location: SourceLocation) -> Stmt {
        self.advance();
        self.consume(TokenKind::LParen);
        let cond = self.parse_expr();
        self.consume(TokenKind::RParen);

        let then_body = self.parse_block();
        let then_branch = Box::new(self.block_stmt(then_body, location.clone()));
        let mut else_branch = None;
        if self.check(&TokenKind::Else) {
            self.advance();
            else_branch = if self.check(&TokenKind::If) {
                Some(Box::new(self.parse_stmt()))
            } else {
                let else_location = self.current_location();
                let else_body = self.parse_block();
                Some(Box::new(self.block_stmt(else_body, else_location)))
            };
        }

        Stmt::new(
            StmtKind::If {
                cond,
                then_branch,
                else_branch,
            },
            location,
        )
    }

    fn parse_for_stmt(&mut self, location: SourceLocation) -> Stmt {
        self.advance();
        self.consume(TokenKind::LParen);

        if let TokenKind::Ident(item_name) = self.current.kind.clone() {
            if self.check_next(&TokenKind::In) {
                self.advance();
                self.consume(TokenKind::In);
                let iterable = self.parse_expr();
                self.consume(TokenKind::RParen);
                let body_stmts = self.parse_block();
                let body = self.block_stmt(body_stmts, location.clone());
                return Stmt::new(
                    StmtKind::ForEach {
                        item_name,
                        iter_name: self.make_temp_name("iter"),
                        index_name: self.make_temp_name("idx"),
                        iterable,
                        body: Box::new(body),
                    },
                    location,
                );
            }
        }

        let init = if self.check(&TokenKind::Comma) {
            None
        } else {
            Some(Box::new(self.parse_for_init(location.clone())))
        };
        self.consume(TokenKind::Comma);
        let cond = if self.check(&TokenKind::Comma) {
            self.literal_expr(Literal::Bool(true), location.clone())
        } else {
            self.parse_expr()
        };
        self.consume(TokenKind::Comma);
        let step = if self.check(&TokenKind::RParen) {
            None
        } else {
            Some(self.parse_expr())
        };
        self.consume(TokenKind::RParen);
        let body_stmts = self.parse_block();
        let body = self.block_stmt(body_stmts, location.clone());
        Stmt::new(
            StmtKind::For {
                init,
                cond,
                step,
                body: Box::new(body),
            },
            location,
        )
    }

    fn parse_for_init(&mut self, location: SourceLocation) -> Stmt {
        if matches!(self.current.kind, TokenKind::Ident(_)) && self.is_decl_start() {
            let ty = self.parse_type();
            let name = match self.current.kind.clone() {
                TokenKind::Ident(name) => {
                    self.advance();
                    name
                }
                _ => self.error("Expected variable name in for initializer"),
            };
            let mut init = None;
            if self.check(&TokenKind::Eq) {
                self.advance();
                init = Some(self.parse_expr());
            }
            return Stmt::new(
                StmtKind::VarDecl {
                    name,
                    ty,
                    init,
                    mutable: true,
                },
                location,
            );
        }

        let expr = self.parse_expr();
        if self.check(&TokenKind::Eq) {
            self.advance();
            let rhs = self.parse_expr();
            Stmt::new(StmtKind::Assign { lhs: expr, rhs }, location)
        } else {
            Stmt::new(StmtKind::Expr(expr), location)
        }
    }

    fn parse_while_stmt(&mut self, location: SourceLocation) -> Stmt {
        self.advance();
        self.consume(TokenKind::LParen);
        let cond = self.parse_expr();
        self.consume(TokenKind::RParen);
        let body_stmts = self.parse_block();
        let body = self.block_stmt(body_stmts, location.clone());
        Stmt::new(
            StmtKind::While {
                cond,
                body: Box::new(body),
            },
            location,
        )
    }

    fn parse_return_stmt(&mut self, location: SourceLocation) -> Stmt {
        self.advance();
        let expr = if self.check(&TokenKind::Semi) {
            None
        } else {
            Some(self.parse_expr())
        };
        self.consume(TokenKind::Semi);
        Stmt::new(StmtKind::Return(expr), location)
    }

    fn parse_expr_or_assign_stmt(&mut self, location: SourceLocation) -> Stmt {
        let expr = self.parse_expr();
        if self.check(&TokenKind::Eq) {
            self.advance();
            let rhs = self.parse_expr();
            self.consume(TokenKind::Semi);
            Stmt::new(StmtKind::Assign { lhs: expr, rhs }, location)
        } else {
            self.consume(TokenKind::Semi);
            Stmt::new(StmtKind::Expr(expr), location)
        }
    }

    fn parse_block(&mut self) -> Vec<Stmt> {
        self.consume(TokenKind::LBrace);
        let mut statements = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.check(&TokenKind::Eof) {
            statements.push(self.parse_stmt());
        }
        self.consume(TokenKind::RBrace);
        statements
    }

    fn parse_expr(&mut self) -> Expr {
        self.parse_logic_or()
    }

    fn parse_logic_or(&mut self) -> Expr {
        let mut expr = self.parse_logic_and();
        while self.check(&TokenKind::Or) {
            let location = self.current_location();
            self.advance();
            let right = self.parse_logic_and();
            expr = Expr::new(
                ExprKind::BinOp(Box::new(expr), BinaryOp::Or, Box::new(right)),
                location,
            );
        }
        expr
    }

    fn parse_logic_and(&mut self) -> Expr {
        let mut expr = self.parse_equality();
        while self.check(&TokenKind::And) {
            let location = self.current_location();
            self.advance();
            let right = self.parse_equality();
            expr = Expr::new(
                ExprKind::BinOp(Box::new(expr), BinaryOp::And, Box::new(right)),
                location,
            );
        }
        expr
    }

    fn parse_equality(&mut self) -> Expr {
        let mut expr = self.parse_comparison();
        while self.check(&TokenKind::EqEq) || self.check(&TokenKind::Neq) {
            let location = self.current_location();
            let op = if self.check(&TokenKind::EqEq) {
                BinaryOp::Eq
            } else {
                BinaryOp::Neq
            };
            self.advance();
            let right = self.parse_comparison();
            expr = Expr::new(
                ExprKind::BinOp(Box::new(expr), op, Box::new(right)),
                location,
            );
        }
        expr
    }

    fn parse_comparison(&mut self) -> Expr {
        let mut expr = self.parse_term();
        while self.check(&TokenKind::Lt)
            || self.check(&TokenKind::Gt)
            || self.check(&TokenKind::Lte)
            || self.check(&TokenKind::Gte)
        {
            let location = self.current_location();
            let op = match self.current.kind {
                TokenKind::Lt => BinaryOp::Lt,
                TokenKind::Gt => BinaryOp::Gt,
                TokenKind::Lte => BinaryOp::Lte,
                TokenKind::Gte => BinaryOp::Gte,
                _ => unreachable!(),
            };
            self.advance();
            let right = self.parse_term();
            expr = Expr::new(
                ExprKind::BinOp(Box::new(expr), op, Box::new(right)),
                location,
            );
        }
        expr
    }

    fn parse_term(&mut self) -> Expr {
        let mut expr = self.parse_factor();
        while self.check(&TokenKind::Plus) || self.check(&TokenKind::Minus) {
            let location = self.current_location();
            let op = if self.check(&TokenKind::Plus) {
                BinaryOp::Add
            } else {
                BinaryOp::Sub
            };
            self.advance();
            let right = self.parse_factor();
            expr = Expr::new(
                ExprKind::BinOp(Box::new(expr), op, Box::new(right)),
                location,
            );
        }
        expr
    }

    fn parse_factor(&mut self) -> Expr {
        let mut expr = self.parse_power();
        while self.check(&TokenKind::Mul)
            || self.check(&TokenKind::Div)
            || self.check(&TokenKind::Mod)
        {
            let location = self.current_location();
            let op = match self.current.kind {
                TokenKind::Mul => BinaryOp::Mul,
                TokenKind::Div => BinaryOp::Div,
                TokenKind::Mod => BinaryOp::Mod,
                _ => unreachable!(),
            };
            self.advance();
            let right = self.parse_power();
            expr = Expr::new(
                ExprKind::BinOp(Box::new(expr), op, Box::new(right)),
                location,
            );
        }
        expr
    }

    fn parse_power(&mut self) -> Expr {
        let mut expr = self.parse_unary();
        while self.check(&TokenKind::Pow) {
            let location = self.current_location();
            self.advance();
            let right = self.parse_unary();
            expr = Expr::new(
                ExprKind::BinOp(Box::new(expr), BinaryOp::Pow, Box::new(right)),
                location,
            );
        }
        expr
    }

    fn parse_unary(&mut self) -> Expr {
        if self.check(&TokenKind::Not) || self.check(&TokenKind::Minus) {
            let location = self.current_location();
            let op = if self.check(&TokenKind::Not) {
                UnaryOp::Not
            } else {
                UnaryOp::Neg
            };
            self.advance();
            let expr = self.parse_unary();
            Expr::new(ExprKind::UnOp(op, Box::new(expr)), location)
        } else {
            self.parse_primary()
        }
    }

    fn parse_primary(&mut self) -> Expr {
        let mut expr = match self.current.kind.clone() {
            TokenKind::NumberInt(value) => {
                let location = self.current_location();
                self.advance();
                self.literal_expr(Literal::Int(value), location)
            }
            TokenKind::NumberFloat(value) => {
                let location = self.current_location();
                self.advance();
                self.literal_expr(Literal::Float(value), location)
            }
            TokenKind::StringLit(value) => {
                let location = self.current_location();
                self.advance();
                self.literal_expr(Literal::String(value), location)
            }
            TokenKind::NewlineLit => {
                let location = self.current_location();
                self.advance();
                self.literal_expr(Literal::String("\n".to_string()), location)
            }
            TokenKind::Ident(name) => {
                let location = self.current_location();
                self.advance();
                match name.as_str() {
                    "true" => self.literal_expr(Literal::Bool(true), location),
                    "false" => self.literal_expr(Literal::Bool(false), location),
                    "null" => self.literal_expr(Literal::Null, location),
                    _ if self.check(&TokenKind::PlusPlus) => {
                        self.advance();
                        Expr::new(ExprKind::PostInc(name), location)
                    }
                    _ if self.check(&TokenKind::MinusMinus) => {
                        self.advance();
                        Expr::new(ExprKind::PostDec(name), location)
                    }
                    _ => self.var_expr(name, location),
                }
            }
            TokenKind::LParen => {
                self.advance();
                let expr = self.parse_expr();
                self.consume(TokenKind::RParen);
                expr
            }
            TokenKind::LBracket => {
                let location = self.current_location();
                self.advance();
                let mut items = Vec::new();
                let mut is_dict = false;
                while !self.check(&TokenKind::RBracket) && !self.check(&TokenKind::Eof) {
                    let key = self.parse_expr();
                    if self.check(&TokenKind::Colon) {
                        is_dict = true;
                        self.advance();
                        let value = self.parse_expr();
                        items.push((key, value));
                    } else {
                        items.push((
                            key,
                            self.literal_expr(Literal::Null, self.current_location()),
                        ));
                    }
                    if self.check(&TokenKind::Comma) {
                        self.advance();
                    }
                }
                self.consume(TokenKind::RBracket);
                if is_dict {
                    Expr::new(ExprKind::DictLit(items), location)
                } else {
                    Expr::new(
                        ExprKind::ArrayLit(items.into_iter().map(|(expr, _)| expr).collect()),
                        location,
                    )
                }
            }
            _ => self.error(&format!("Unexpected token: {:?}", self.current.kind)),
        };

        loop {
            if self.check(&TokenKind::LParen) {
                let location = expr.location.clone();
                self.advance();
                let mut args = Vec::new();
                while !self.check(&TokenKind::RParen) {
                    args.push(self.parse_expr());
                    if self.check(&TokenKind::Comma) {
                        self.advance();
                    }
                }
                self.consume(TokenKind::RParen);
                expr = Expr::new(ExprKind::Call(Box::new(expr), args), location);
            } else if self.check(&TokenKind::LBracket) {
                let location = expr.location.clone();
                self.advance();
                let index = self.parse_expr();
                self.consume(TokenKind::RBracket);
                expr = Expr::new(ExprKind::Index(Box::new(expr), Box::new(index)), location);
            } else if self.check(&TokenKind::Dot) {
                let location = expr.location.clone();
                self.advance();
                let property = match self.current.kind.clone() {
                    TokenKind::Ident(name) => {
                        self.advance();
                        name
                    }
                    _ => self.error("Expected property name after '.'"),
                };
                expr = Expr::new(ExprKind::PropAccess(Box::new(expr), property), location);
            } else {
                break;
            }
        }

        expr
    }
}
