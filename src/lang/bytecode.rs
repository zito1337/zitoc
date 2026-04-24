use serde::{Deserialize, Serialize};

use crate::lang::common::SourceLocation;
use crate::lang::types::{EnumTemplate, Literal, StructTemplate, ZType};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Instruction {
    pub opcode: OpCode,
    pub location: SourceLocation,
}

impl Instruction {
    pub fn new(opcode: OpCode, location: SourceLocation) -> Self {
        Self { opcode, location }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CompareOp {
    Eq,
    Neq,
    Lt,
    Gt,
    Lte,
    Gte,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CompareOperand {
    Local(usize),
    Int(i64),
    Float(f64),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OpCode {
    Push(Literal),
    Pop,
    Dup,
    ToBool,
    LoadGlobal(String),
    StoreGlobal(String),
    DefGlobal(String, ZType, bool),
    AliasGlobal(String, String),
    DefUnit(String),
    LoadLocal(usize),
    StoreLocal(usize),
    DefLocal(usize, ZType, bool),
    LocalAddAssign(usize),
    LocalSubAssign(usize),
    LocalMulAssign(usize),
    LocalDivAssign(usize),
    LocalModAssign(usize),
    PostIncLocal(usize),
    PostDecLocal(usize),
    IncLocal(usize),
    DecLocal(usize),
    LocalAddScaledLocal(usize, usize, i64, i64),
    CountedScaledLoop(usize, CompareOperand, CompareOp, usize, i64, i64),
    CountedRandomLoop(
        usize,
        CompareOperand,
        CompareOp,
        usize,
        CompareOperand,
        CompareOperand,
    ),
    LoadElem,
    StoreElem,
    LoadProp(String),
    StoreProp(String),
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
    Not,
    Jmp(usize),
    JmpIfFalse(usize),
    JmpIfTrue(usize),
    JmpIfLocalCmpFalse(usize, CompareOperand, CompareOp, usize),
    Call(usize),
    CallBuiltin(String, usize),
    CallMethod(String, usize),
    MakeArray(usize),
    MakeDict(usize),
    DefFunc(String, usize, usize, Vec<Instruction>),
    DefStruct(StructTemplate),
    DefEnum(EnumTemplate),
    DefExtern(String, String, String, Vec<ZType>, ZType),
    TryStart(usize),
    TryEnd,
    Throw,
    Ret,
    CallMain,
}
