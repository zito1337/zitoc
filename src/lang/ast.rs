use crate::lang::common::SourceLocation;
use crate::lang::types::{EnumTemplate, Literal, StructTemplate, ZType};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Eq,
    Neq,
    Lt,
    Gt,
    Lte,
    Gte,
    And,
    Or,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Not,
    Neg,
}

#[derive(Debug, Clone)]
pub struct FunctionParam {
    pub name: String,
    pub ty: ZType,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct Function {
    pub name: String,
    pub params: Vec<FunctionParam>,
    pub return_type: ZType,
    pub body: Vec<Stmt>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct ExternFunctionDecl {
    pub original_name: String,
    pub alias: String,
    pub params: Vec<ZType>,
    pub return_type: ZType,
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub location: SourceLocation,
}

impl Expr {
    pub fn new(kind: ExprKind, location: SourceLocation) -> Self {
        Self { kind, location }
    }
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    Literal(Literal),
    Var(String),
    BinOp(Box<Expr>, BinaryOp, Box<Expr>),
    UnOp(UnaryOp, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    ArrayLit(Vec<Expr>),
    DictLit(Vec<(Expr, Expr)>),
    Index(Box<Expr>, Box<Expr>),
    PropAccess(Box<Expr>, String),
    PostInc(String),
    PostDec(String),
}

#[derive(Debug, Clone)]
pub struct Stmt {
    pub kind: StmtKind,
    pub location: SourceLocation,
}

impl Stmt {
    pub fn new(kind: StmtKind, location: SourceLocation) -> Self {
        Self { kind, location }
    }
}

#[derive(Debug, Clone)]
pub enum StmtKind {
    VarDecl {
        name: String,
        ty: ZType,
        init: Option<Expr>,
        mutable: bool,
    },
    Expr(Expr),
    Block(Vec<Stmt>),
    If {
        cond: Expr,
        then_branch: Box<Stmt>,
        else_branch: Option<Box<Stmt>>,
    },
    While {
        cond: Expr,
        body: Box<Stmt>,
    },
    For {
        init: Option<Box<Stmt>>,
        cond: Expr,
        step: Option<Expr>,
        body: Box<Stmt>,
    },
    ForEach {
        item_name: String,
        iter_name: String,
        index_name: String,
        iterable: Expr,
        body: Box<Stmt>,
    },
    Break,
    Continue,
    Return(Option<Expr>),
    FuncDecl(Function),
    StructDecl(StructTemplate),
    UnitDecl {
        name: String,
        body: Vec<Stmt>,
        expose_members: bool,
    },
    Match {
        subject: Expr,
        branches: Vec<(Expr, Box<Stmt>)>,
        default_branch: Option<Box<Stmt>>,
    },
    Assign {
        lhs: Expr,
        rhs: Expr,
    },
    TryCatch {
        try_block: Box<Stmt>,
        err_var: String,
        catch_block: Box<Stmt>,
    },
    ExternDecl {
        lib: String,
        functions: Vec<ExternFunctionDecl>,
    },
    InlineAsm {
        code: String,
    },
    EnumDecl(EnumTemplate),
}
