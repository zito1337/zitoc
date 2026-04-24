use std::collections::{HashMap, HashSet};

use crate::lang::ast::{BinaryOp, Expr, ExprKind, Function, Stmt, StmtKind, UnaryOp};
use crate::lang::bytecode::{CompareOp, CompareOperand, Instruction, OpCode};
use crate::lang::common::SourceLocation;
use crate::lang::types::{Literal, ZType};

#[derive(Default)]
struct LoopContext {
    break_jumps: Vec<usize>,
    continue_jumps: Vec<usize>,
}

pub struct Compiler {
    bytecode: Vec<Instruction>,
    locals: Vec<String>,
    is_func: bool,
    current_unit: Option<String>,
    current_unit_members: HashSet<String>,
    visible_globals: HashMap<String, String>,
    loop_stack: Vec<LoopContext>,
}

impl Compiler {
    pub fn new(is_func: bool) -> Self {
        Self {
            bytecode: Vec::new(),
            locals: Vec::new(),
            is_func,
            current_unit: None,
            current_unit_members: HashSet::new(),
            visible_globals: HashMap::new(),
            loop_stack: Vec::new(),
        }
    }

    fn child(&self, is_func: bool) -> Self {
        Self {
            bytecode: Vec::new(),
            locals: Vec::new(),
            is_func,
            current_unit: self.current_unit.clone(),
            current_unit_members: self.current_unit_members.clone(),
            visible_globals: self.visible_globals.clone(),
            loop_stack: Vec::new(),
        }
    }

    pub fn compile(&mut self, ast: &[Stmt], is_root: bool) -> Vec<Instruction> {
        for stmt in ast {
            self.compile_stmt(stmt);
        }

        if is_root {
            let main_location = ast
                .iter()
                .find_map(|stmt| match &stmt.kind {
                    StmtKind::FuncDecl(function) if function.name == "main" => {
                        Some(stmt.location.clone())
                    }
                    StmtKind::UnitDecl { body, .. } => {
                        body.iter().find_map(|nested| match &nested.kind {
                            StmtKind::FuncDecl(function) if function.name == "main" => {
                                Some(nested.location.clone())
                            }
                            _ => None,
                        })
                    }
                    _ => None,
                })
                .unwrap_or_else(SourceLocation::unknown);
            self.emit(main_location, OpCode::CallMain);
            self.emit(SourceLocation::unknown(), OpCode::Ret);
        }

        self.bytecode.clone()
    }

    fn emit(&mut self, location: SourceLocation, opcode: OpCode) {
        self.bytecode.push(Instruction::new(opcode, location));
    }

    fn patch_opcode(&mut self, index: usize, opcode: OpCode) {
        self.bytecode[index].opcode = opcode;
    }

    fn patch_jump_target(&mut self, index: usize, target: usize) {
        let opcode = self.bytecode[index].opcode.clone();
        self.bytecode[index].opcode = match opcode {
            OpCode::Jmp(_) => OpCode::Jmp(target),
            OpCode::JmpIfFalse(_) => OpCode::JmpIfFalse(target),
            OpCode::JmpIfTrue(_) => OpCode::JmpIfTrue(target),
            OpCode::JmpIfLocalCmpFalse(left, right, op, _) => {
                OpCode::JmpIfLocalCmpFalse(left, right, op, target)
            }
            OpCode::TryStart(_) => OpCode::TryStart(target),
            other => other,
        };
    }

    fn compile_error(&self, location: &SourceLocation, message: &str) -> ! {
        eprintln!(
            "[Zito Compile Error] at {}: {}",
            location.display(),
            message
        );
        std::process::exit(1);
    }

    fn qualify_decl_name(&self, name: &str) -> String {
        match &self.current_unit {
            Some(unit) => format!("{unit}::{name}"),
            None => name.to_string(),
        }
    }

    fn resolve_global_name(&self, name: &str) -> String {
        if self.current_unit_members.contains(name) {
            self.qualify_decl_name(name)
        } else {
            self.visible_globals
                .get(name)
                .cloned()
                .unwrap_or_else(|| name.to_string())
        }
    }

    fn qualify_type(&self, ty: &ZType) -> ZType {
        match ty {
            ZType::Array(inner) => ZType::Array(Box::new(self.qualify_type(inner))),
            ZType::Dict(key, value) => ZType::Dict(
                Box::new(self.qualify_type(key)),
                Box::new(self.qualify_type(value)),
            ),
            ZType::Named(name) => {
                if self.current_unit_members.contains(name) {
                    ZType::Named(self.qualify_decl_name(name))
                } else {
                    ZType::Named(
                        self.visible_globals
                            .get(name)
                            .cloned()
                            .unwrap_or_else(|| name.clone()),
                    )
                }
            }
            _ => ty.clone(),
        }
    }

    fn declared_names(statements: &[Stmt]) -> HashSet<String> {
        let mut names = HashSet::new();
        for stmt in statements {
            match &stmt.kind {
                StmtKind::VarDecl { name, .. } => {
                    names.insert(name.clone());
                }
                StmtKind::FuncDecl(function) => {
                    names.insert(function.name.clone());
                }
                StmtKind::StructDecl(template) => {
                    names.insert(template.name.clone());
                }
                StmtKind::EnumDecl(template) => {
                    names.insert(template.name.clone());
                }
                StmtKind::ExternDecl { functions, .. } => {
                    for function in functions {
                        names.insert(function.alias.clone());
                    }
                }
                StmtKind::UnitDecl { name, .. } => {
                    names.insert(name.clone());
                }
                _ => {}
            }
        }
        names
    }

    fn compile_stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::UnitDecl {
                name,
                body,
                expose_members,
            } => self.compile_unit(stmt, name, body, *expose_members),
            StmtKind::ExternDecl { lib, functions } => {
                for function in functions {
                    self.emit(
                        stmt.location.clone(),
                        OpCode::DefExtern(
                            lib.clone(),
                            function.original_name.clone(),
                            self.qualify_decl_name(&function.alias),
                            function
                                .params
                                .iter()
                                .map(|ty| self.qualify_type(ty))
                                .collect(),
                            self.qualify_type(&function.return_type),
                        ),
                    );
                }
            }
            StmtKind::InlineAsm { .. } => {
                self.compile_error(
                    &stmt.location,
                    "Inline asm is not supported by the VM backend",
                );
            }
            StmtKind::EnumDecl(template) => {
                let mut template = template.clone();
                template.name = self.qualify_decl_name(&template.name);
                for variant in &mut template.variants {
                    variant.fields = variant
                        .fields
                        .iter()
                        .map(|ty| self.qualify_type(ty))
                        .collect();
                }
                self.emit(stmt.location.clone(), OpCode::DefEnum(template));
            }
            StmtKind::StructDecl(template) => {
                let mut template = template.clone();
                template.name = self.qualify_decl_name(&template.name);
                for field in &mut template.fields {
                    field.ty = self.qualify_type(&field.ty);
                }
                self.emit(stmt.location.clone(), OpCode::DefStruct(template));
            }
            StmtKind::FuncDecl(function) => self.compile_function(stmt, function),
            StmtKind::VarDecl {
                name,
                ty,
                init,
                mutable,
            } => {
                if let Some(expr) = init {
                    self.compile_expr(expr);
                } else {
                    self.emit(stmt.location.clone(), OpCode::Push(Literal::Null));
                }
                if self.is_func {
                    let idx = self.locals.len();
                    self.locals.push(name.clone());
                    self.emit(
                        stmt.location.clone(),
                        OpCode::DefLocal(idx, self.qualify_type(ty), *mutable),
                    );
                } else {
                    self.emit(
                        stmt.location.clone(),
                        OpCode::DefGlobal(
                            self.qualify_decl_name(name),
                            self.qualify_type(ty),
                            *mutable,
                        ),
                    );
                }
            }
            StmtKind::Expr(expr) => {
                if !self.compile_expr_stmt(expr, &stmt.location) {
                    self.compile_expr(expr);
                    self.emit(stmt.location.clone(), OpCode::Pop);
                }
            }
            StmtKind::Assign { lhs, rhs } => self.compile_assign(lhs, rhs, &stmt.location),
            StmtKind::TryCatch {
                try_block,
                err_var,
                catch_block,
            } => {
                let try_index = self.bytecode.len();
                self.emit(stmt.location.clone(), OpCode::TryStart(0));
                self.compile_stmt(try_block);
                self.emit(stmt.location.clone(), OpCode::TryEnd);
                let end_jump = self.bytecode.len();
                self.emit(stmt.location.clone(), OpCode::Jmp(0));
                self.patch_jump_target(try_index, self.bytecode.len());

                if self.is_func {
                    let idx = self.locals.len();
                    self.locals.push(err_var.clone());
                    self.emit(
                        stmt.location.clone(),
                        OpCode::DefLocal(idx, ZType::string(), true),
                    );
                } else {
                    self.emit(
                        stmt.location.clone(),
                        OpCode::DefGlobal(self.qualify_decl_name(err_var), ZType::string(), true),
                    );
                }
                self.compile_stmt(catch_block);
                self.patch_opcode(end_jump, OpCode::Jmp(self.bytecode.len()));
            }
            StmtKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let false_jump = self.emit_condition_jump_false(cond, &stmt.location);
                self.compile_stmt(then_branch);
                let end_jump = self.bytecode.len();
                self.emit(stmt.location.clone(), OpCode::Jmp(0));
                let else_start = self.bytecode.len();
                self.patch_jump_target(false_jump, else_start);
                if let Some(else_branch) = else_branch {
                    self.compile_stmt(else_branch);
                }
                self.patch_jump_target(end_jump, self.bytecode.len());
            }
            StmtKind::While { cond, body } => self.compile_while(stmt, cond, body),
            StmtKind::For {
                init,
                cond,
                step,
                body,
            } => self.compile_for(stmt, init.as_deref(), cond, step.as_ref(), body),
            StmtKind::ForEach {
                item_name,
                iter_name,
                index_name,
                iterable,
                body,
            } => self.compile_foreach(stmt, item_name, iter_name, index_name, iterable, body),
            StmtKind::Break => {
                if self.loop_stack.is_empty() {
                    self.compile_error(&stmt.location, "`break` can only be used inside loops");
                }
                let jump = self.bytecode.len();
                self.emit(stmt.location.clone(), OpCode::Jmp(0));
                self.loop_stack.last_mut().unwrap().break_jumps.push(jump);
            }
            StmtKind::Continue => {
                if self.loop_stack.is_empty() {
                    self.compile_error(&stmt.location, "`continue` can only be used inside loops");
                }
                let jump = self.bytecode.len();
                self.emit(stmt.location.clone(), OpCode::Jmp(0));
                self.loop_stack
                    .last_mut()
                    .unwrap()
                    .continue_jumps
                    .push(jump);
            }
            StmtKind::Match {
                subject,
                branches,
                default_branch,
            } => {
                self.compile_expr(subject);
                let mut end_jumps = Vec::new();
                for (value, branch) in branches {
                    self.emit(stmt.location.clone(), OpCode::Dup);
                    self.compile_expr(value);
                    self.emit(stmt.location.clone(), OpCode::Eq);
                    let next_jump = self.bytecode.len();
                    self.emit(stmt.location.clone(), OpCode::JmpIfFalse(0));
                    self.emit(stmt.location.clone(), OpCode::Pop);
                    self.compile_stmt(branch);
                    end_jumps.push(self.bytecode.len());
                    self.emit(stmt.location.clone(), OpCode::Jmp(0));
                    self.patch_jump_target(next_jump, self.bytecode.len());
                }
                self.emit(stmt.location.clone(), OpCode::Pop);
                if let Some(default_branch) = default_branch {
                    self.compile_stmt(default_branch);
                }
                let end = self.bytecode.len();
                for jump in end_jumps {
                    self.patch_jump_target(jump, end);
                }
            }
            StmtKind::Block(statements) => {
                for statement in statements {
                    self.compile_stmt(statement);
                }
            }
            StmtKind::Return(expr) => {
                if let Some(expr) = expr {
                    self.compile_expr(expr);
                } else {
                    self.emit(stmt.location.clone(), OpCode::Push(Literal::Null));
                }
                self.emit(stmt.location.clone(), OpCode::Ret);
            }
        }
    }

    fn compile_unit(&mut self, stmt: &Stmt, name: &str, body: &[Stmt], expose_members: bool) {
        let full_name = self.qualify_decl_name(name);
        self.emit(stmt.location.clone(), OpCode::DefUnit(full_name.clone()));

        let previous_unit = self.current_unit.clone();
        let previous_members = self.current_unit_members.clone();
        self.current_unit = Some(full_name.clone());
        self.current_unit_members = Self::declared_names(body);

        for statement in body {
            self.compile_stmt(statement);
        }

        if expose_members {
            let members = self
                .current_unit_members
                .iter()
                .cloned()
                .collect::<Vec<_>>();
            for member in members {
                self.visible_globals
                    .insert(member.clone(), format!("{full_name}::{member}"));
                self.emit(
                    stmt.location.clone(),
                    OpCode::AliasGlobal(member.clone(), format!("{full_name}::{member}")),
                );
            }
        }

        self.current_unit = previous_unit;
        self.current_unit_members = previous_members;
    }

    fn compile_function(&mut self, stmt: &Stmt, function: &Function) {
        let mut child = self.child(true);
        for param in function.params.iter().rev() {
            child.locals.push(param.name.clone());
            let idx = child.locals.len() - 1;
            child.emit(
                stmt.location.clone(),
                OpCode::DefLocal(idx, child.qualify_type(&param.ty), true),
            );
        }
        for statement in &function.body {
            child.compile_stmt(statement);
        }
        child.emit(stmt.location.clone(), OpCode::Push(Literal::Null));
        child.emit(stmt.location.clone(), OpCode::Ret);

        self.emit(
            stmt.location.clone(),
            OpCode::DefFunc(
                self.qualify_decl_name(&function.name),
                function.params.len(),
                child.locals.len(),
                child.bytecode,
            ),
        );
    }

    fn compile_while(&mut self, stmt: &Stmt, cond: &Expr, body: &Stmt) {
        if self.try_compile_counted_scaled_loop(stmt, cond, body) {
            return;
        }
        if self.try_compile_counted_random_loop(stmt, cond, body) {
            return;
        }

        let start = self.bytecode.len();
        let false_jump = self.emit_condition_jump_false(cond, &stmt.location);

        self.loop_stack.push(LoopContext::default());
        self.compile_stmt(body);
        self.emit(stmt.location.clone(), OpCode::Jmp(start));
        let end = self.bytecode.len();
        let loop_ctx = self.loop_stack.pop().unwrap();

        self.patch_jump_target(false_jump, end);
        for jump in loop_ctx.continue_jumps {
            self.patch_jump_target(jump, start);
        }
        for jump in loop_ctx.break_jumps {
            self.patch_jump_target(jump, end);
        }
    }

    fn compile_for(
        &mut self,
        stmt: &Stmt,
        init: Option<&Stmt>,
        cond: &Expr,
        step: Option<&Expr>,
        body: &Stmt,
    ) {
        if let Some(init) = init {
            self.compile_stmt(init);
        }

        let start = self.bytecode.len();
        let false_jump = self.emit_condition_jump_false(cond, &stmt.location);

        self.loop_stack.push(LoopContext::default());
        self.compile_stmt(body);
        let continue_target = self.bytecode.len();
        if let Some(step) = step {
            self.compile_expr(step);
            self.emit(stmt.location.clone(), OpCode::Pop);
        }
        self.emit(stmt.location.clone(), OpCode::Jmp(start));
        let end = self.bytecode.len();
        let loop_ctx = self.loop_stack.pop().unwrap();

        self.patch_jump_target(false_jump, end);
        for jump in loop_ctx.continue_jumps {
            self.patch_jump_target(jump, continue_target);
        }
        for jump in loop_ctx.break_jumps {
            self.patch_jump_target(jump, end);
        }
    }

    fn compile_foreach(
        &mut self,
        stmt: &Stmt,
        item_name: &str,
        iter_name: &str,
        index_name: &str,
        iterable: &Expr,
        body: &Stmt,
    ) {
        let iter_decl = Stmt::new(
            StmtKind::VarDecl {
                name: iter_name.to_string(),
                ty: ZType::Any,
                init: Some(iterable.clone()),
                mutable: true,
            },
            stmt.location.clone(),
        );
        self.compile_stmt(&iter_decl);

        let index_decl = Stmt::new(
            StmtKind::VarDecl {
                name: index_name.to_string(),
                ty: ZType::int(),
                init: Some(Expr::new(
                    ExprKind::Literal(Literal::Int(1)),
                    stmt.location.clone(),
                )),
                mutable: true,
            },
            stmt.location.clone(),
        );
        self.compile_stmt(&index_decl);

        let start = self.bytecode.len();
        let cond = Expr::new(
            ExprKind::BinOp(
                Box::new(Expr::new(
                    ExprKind::Var(index_name.to_string()),
                    stmt.location.clone(),
                )),
                BinaryOp::Lte,
                Box::new(Expr::new(
                    ExprKind::Call(
                        Box::new(Expr::new(
                            ExprKind::PropAccess(
                                Box::new(Expr::new(
                                    ExprKind::Var(iter_name.to_string()),
                                    stmt.location.clone(),
                                )),
                                "mlength".to_string(),
                            ),
                            stmt.location.clone(),
                        )),
                        Vec::new(),
                    ),
                    stmt.location.clone(),
                )),
            ),
            stmt.location.clone(),
        );
        let false_jump = self.emit_condition_jump_false(&cond, &stmt.location);

        self.loop_stack.push(LoopContext::default());
        let item_decl = Stmt::new(
            StmtKind::VarDecl {
                name: item_name.to_string(),
                ty: ZType::Any,
                init: Some(Expr::new(
                    ExprKind::Index(
                        Box::new(Expr::new(
                            ExprKind::Var(iter_name.to_string()),
                            stmt.location.clone(),
                        )),
                        Box::new(Expr::new(
                            ExprKind::Var(index_name.to_string()),
                            stmt.location.clone(),
                        )),
                    ),
                    stmt.location.clone(),
                )),
                mutable: true,
            },
            stmt.location.clone(),
        );
        self.compile_stmt(&item_decl);
        self.compile_stmt(body);

        let continue_target = self.bytecode.len();
        self.compile_expr(&Expr::new(
            ExprKind::PostInc(index_name.to_string()),
            stmt.location.clone(),
        ));
        self.emit(stmt.location.clone(), OpCode::Pop);
        self.emit(stmt.location.clone(), OpCode::Jmp(start));
        let end = self.bytecode.len();
        let loop_ctx = self.loop_stack.pop().unwrap();

        self.patch_jump_target(false_jump, end);
        for jump in loop_ctx.continue_jumps {
            self.patch_jump_target(jump, continue_target);
        }
        for jump in loop_ctx.break_jumps {
            self.patch_jump_target(jump, end);
        }
    }

    fn compile_assign(&mut self, lhs: &Expr, rhs: &Expr, location: &SourceLocation) {
        match &lhs.kind {
            ExprKind::PropAccess(object, property) => {
                self.compile_expr(object);
                self.compile_expr(rhs);
                self.emit(location.clone(), OpCode::StoreProp(property.clone()));
            }
            ExprKind::Var(name) => {
                if self.try_compile_local_scaled_add_assign(name, rhs, location) {
                    return;
                }
                if self.is_func {
                    if let Some(idx) = self.locals.iter().rposition(|local| local == name) {
                        if let ExprKind::BinOp(left, op, right) = &rhs.kind {
                            if matches!(&left.kind, ExprKind::Var(left_name) if left_name == name) {
                                let opcode = match op {
                                    BinaryOp::Add => Some(OpCode::LocalAddAssign(idx)),
                                    BinaryOp::Sub => Some(OpCode::LocalSubAssign(idx)),
                                    BinaryOp::Mul => Some(OpCode::LocalMulAssign(idx)),
                                    BinaryOp::Div => Some(OpCode::LocalDivAssign(idx)),
                                    BinaryOp::Mod => Some(OpCode::LocalModAssign(idx)),
                                    _ => None,
                                };
                                if let Some(opcode) = opcode {
                                    self.compile_expr(right);
                                    self.emit(location.clone(), opcode);
                                    return;
                                }
                            }
                        }
                    }
                }
                self.compile_expr(rhs);
                if self.is_func {
                    if let Some(idx) = self.locals.iter().rposition(|local| local == name) {
                        self.emit(location.clone(), OpCode::StoreLocal(idx));
                    } else {
                        self.emit(
                            location.clone(),
                            OpCode::StoreGlobal(self.resolve_global_name(name)),
                        );
                    }
                } else {
                    self.emit(
                        location.clone(),
                        OpCode::StoreGlobal(self.resolve_global_name(name)),
                    );
                }
            }
            ExprKind::Index(object, index) => {
                self.compile_expr(object);
                self.compile_expr(index);
                self.compile_expr(rhs);
                self.emit(location.clone(), OpCode::StoreElem);
            }
            _ => self.compile_error(location, "Invalid assignment target"),
        }
    }

    fn compile_expr(&mut self, expr: &Expr) {
        if let Some(literal) = Self::fold_expr(expr) {
            self.emit(expr.location.clone(), OpCode::Push(literal));
            return;
        }

        match &expr.kind {
            ExprKind::Literal(literal) => {
                self.emit(expr.location.clone(), OpCode::Push(literal.clone()));
            }
            ExprKind::Var(name) => self.compile_variable_load(name, &expr.location),
            ExprKind::PropAccess(object, property) => {
                self.compile_expr(object);
                self.emit(expr.location.clone(), OpCode::LoadProp(property.clone()));
            }
            ExprKind::BinOp(left, BinaryOp::And, right) => {
                self.compile_short_circuit_and(expr, left, right);
            }
            ExprKind::BinOp(left, BinaryOp::Or, right) => {
                self.compile_short_circuit_or(expr, left, right);
            }
            ExprKind::BinOp(left, op, right) => {
                self.compile_expr(left);
                self.compile_expr(right);
                let opcode = match op {
                    BinaryOp::Add => OpCode::Add,
                    BinaryOp::Sub => OpCode::Sub,
                    BinaryOp::Mul => OpCode::Mul,
                    BinaryOp::Div => OpCode::Div,
                    BinaryOp::Mod => OpCode::Mod,
                    BinaryOp::Pow => OpCode::Pow,
                    BinaryOp::Eq => OpCode::Eq,
                    BinaryOp::Neq => OpCode::Neq,
                    BinaryOp::Lt => OpCode::Lt,
                    BinaryOp::Gt => OpCode::Gt,
                    BinaryOp::Lte => OpCode::Lte,
                    BinaryOp::Gte => OpCode::Gte,
                    BinaryOp::And | BinaryOp::Or => unreachable!(),
                };
                self.emit(expr.location.clone(), opcode);
            }
            ExprKind::UnOp(op, value) => match op {
                UnaryOp::Not => {
                    self.compile_expr(value);
                    self.emit(expr.location.clone(), OpCode::Not);
                }
                UnaryOp::Neg => {
                    self.emit(expr.location.clone(), OpCode::Push(Literal::Int(0)));
                    self.compile_expr(value);
                    self.emit(expr.location.clone(), OpCode::Sub);
                }
            },
            ExprKind::PostInc(name) => self.compile_postfix(expr, name, true),
            ExprKind::PostDec(name) => self.compile_postfix(expr, name, false),
            ExprKind::Call(callee, args) => match &callee.kind {
                ExprKind::Var(name) if Self::builtin_names().contains(&name.as_str()) => {
                    for arg in args {
                        self.compile_expr(arg);
                    }
                    self.emit(
                        expr.location.clone(),
                        OpCode::CallBuiltin(name.clone(), args.len()),
                    );
                }
                ExprKind::PropAccess(object, method) => {
                    self.compile_expr(object);
                    for arg in args {
                        self.compile_expr(arg);
                    }
                    self.emit(
                        expr.location.clone(),
                        OpCode::CallMethod(method.clone(), args.len()),
                    );
                }
                _ => {
                    for arg in args {
                        self.compile_expr(arg);
                    }
                    self.compile_expr(callee);
                    self.emit(expr.location.clone(), OpCode::Call(args.len()));
                }
            },
            ExprKind::ArrayLit(items) => {
                for item in items {
                    self.compile_expr(item);
                }
                self.emit(expr.location.clone(), OpCode::MakeArray(items.len()));
            }
            ExprKind::DictLit(items) => {
                for (key, value) in items {
                    self.compile_expr(key);
                    self.compile_expr(value);
                }
                self.emit(expr.location.clone(), OpCode::MakeDict(items.len()));
            }
            ExprKind::Index(object, index) => {
                self.compile_expr(object);
                self.compile_expr(index);
                self.emit(expr.location.clone(), OpCode::LoadElem);
            }
        }
    }

    fn compile_expr_stmt(&mut self, expr: &Expr, location: &SourceLocation) -> bool {
        match &expr.kind {
            ExprKind::PostInc(name) => {
                if let Some(idx) = self.local_slot(name) {
                    self.emit(location.clone(), OpCode::IncLocal(idx));
                    true
                } else {
                    false
                }
            }
            ExprKind::PostDec(name) => {
                if let Some(idx) = self.local_slot(name) {
                    self.emit(location.clone(), OpCode::DecLocal(idx));
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    fn compile_short_circuit_and(&mut self, expr: &Expr, left: &Expr, right: &Expr) {
        self.compile_expr(left);
        self.emit(expr.location.clone(), OpCode::ToBool);
        let false_jump = self.bytecode.len();
        self.emit(expr.location.clone(), OpCode::JmpIfFalse(0));
        self.compile_expr(right);
        self.emit(expr.location.clone(), OpCode::ToBool);
        let end_jump = self.bytecode.len();
        self.emit(expr.location.clone(), OpCode::Jmp(0));
        let false_label = self.bytecode.len();
        self.emit(expr.location.clone(), OpCode::Push(Literal::Bool(false)));
        let end = self.bytecode.len();
        self.patch_opcode(false_jump, OpCode::JmpIfFalse(false_label));
        self.patch_opcode(end_jump, OpCode::Jmp(end));
    }

    fn compile_short_circuit_or(&mut self, expr: &Expr, left: &Expr, right: &Expr) {
        self.compile_expr(left);
        self.emit(expr.location.clone(), OpCode::ToBool);
        let true_jump = self.bytecode.len();
        self.emit(expr.location.clone(), OpCode::JmpIfTrue(0));
        self.compile_expr(right);
        self.emit(expr.location.clone(), OpCode::ToBool);
        let end_jump = self.bytecode.len();
        self.emit(expr.location.clone(), OpCode::Jmp(0));
        let true_label = self.bytecode.len();
        self.emit(expr.location.clone(), OpCode::Push(Literal::Bool(true)));
        let end = self.bytecode.len();
        self.patch_opcode(true_jump, OpCode::JmpIfTrue(true_label));
        self.patch_opcode(end_jump, OpCode::Jmp(end));
    }

    fn compile_variable_load(&mut self, name: &str, location: &SourceLocation) {
        if self.is_func {
            if let Some(idx) = self.locals.iter().rposition(|local| local == name) {
                self.emit(location.clone(), OpCode::LoadLocal(idx));
            } else {
                self.emit(
                    location.clone(),
                    OpCode::LoadGlobal(self.resolve_global_name(name)),
                );
            }
        } else {
            self.emit(
                location.clone(),
                OpCode::LoadGlobal(self.resolve_global_name(name)),
            );
        }
    }

    fn compile_postfix(&mut self, expr: &Expr, name: &str, increment: bool) {
        if self.is_func {
            if let Some(idx) = self.locals.iter().rposition(|local| local == name) {
                self.emit(
                    expr.location.clone(),
                    if increment {
                        OpCode::PostIncLocal(idx)
                    } else {
                        OpCode::PostDecLocal(idx)
                    },
                );
                return;
            }
        }
        self.compile_variable_load(name, &expr.location);
        self.emit(expr.location.clone(), OpCode::Dup);
        self.emit(expr.location.clone(), OpCode::Push(Literal::Int(1)));
        self.emit(
            expr.location.clone(),
            if increment { OpCode::Add } else { OpCode::Sub },
        );
        if self.is_func {
            if let Some(idx) = self.locals.iter().rposition(|local| local == name) {
                self.emit(expr.location.clone(), OpCode::StoreLocal(idx));
            } else {
                self.emit(
                    expr.location.clone(),
                    OpCode::StoreGlobal(self.resolve_global_name(name)),
                );
            }
        } else {
            self.emit(
                expr.location.clone(),
                OpCode::StoreGlobal(self.resolve_global_name(name)),
            );
        }
    }

    fn emit_condition_jump_false(&mut self, cond: &Expr, location: &SourceLocation) -> usize {
        if let Some(opcode) = self.try_compile_local_compare_jump_false(cond) {
            let jump = self.bytecode.len();
            self.emit(location.clone(), opcode);
            return jump;
        }

        self.compile_expr(cond);
        if !Self::expr_produces_bool(cond) {
            self.emit(location.clone(), OpCode::ToBool);
        }
        let jump = self.bytecode.len();
        self.emit(location.clone(), OpCode::JmpIfFalse(0));
        jump
    }

    fn try_compile_local_compare_jump_false(&self, cond: &Expr) -> Option<OpCode> {
        let ExprKind::BinOp(left, op, right) = &cond.kind else {
            return None;
        };
        let compare_op = Self::compare_op(*op)?;

        if let ExprKind::Var(name) = &left.kind {
            let left_idx = self.local_slot(name)?;
            let right_operand = self.compare_operand(right)?;
            return Some(OpCode::JmpIfLocalCmpFalse(
                left_idx,
                right_operand,
                compare_op,
                0,
            ));
        }

        if let ExprKind::Var(name) = &right.kind {
            let left_idx = self.local_slot(name)?;
            let left_operand = self.compare_operand(left)?;
            return Some(OpCode::JmpIfLocalCmpFalse(
                left_idx,
                left_operand,
                Self::swap_compare_op(compare_op),
                0,
            ));
        }

        None
    }

    fn try_compile_local_scaled_add_assign(
        &mut self,
        target_name: &str,
        rhs: &Expr,
        location: &SourceLocation,
    ) -> bool {
        let Some(target_idx) = self.local_slot(target_name) else {
            return false;
        };

        let ExprKind::BinOp(left, BinaryOp::Add, right) = &rhs.kind else {
            return false;
        };

        let plan = match &left.kind {
            ExprKind::Var(name) if name == target_name => self.extract_scaled_local(right),
            _ => match &right.kind {
                ExprKind::Var(name) if name == target_name => self.extract_scaled_local(left),
                _ => None,
            },
        };

        let Some((source_idx, mul, div)) = plan else {
            return false;
        };

        self.emit(
            location.clone(),
            OpCode::LocalAddScaledLocal(target_idx, source_idx, mul, div),
        );
        true
    }

    fn try_compile_counted_scaled_loop(&mut self, stmt: &Stmt, cond: &Expr, body: &Stmt) -> bool {
        if !self.is_func {
            return false;
        }

        let ExprKind::BinOp(left, op, right) = &cond.kind else {
            return false;
        };
        let compare_op = match op {
            BinaryOp::Lt => CompareOp::Lt,
            BinaryOp::Lte => CompareOp::Lte,
            _ => return false,
        };
        let ExprKind::Var(index_name) = &left.kind else {
            return false;
        };
        let Some(index_idx) = self.local_slot(index_name) else {
            return false;
        };
        let Some(limit_operand) = self.compare_operand(right) else {
            return false;
        };

        let statements = match &body.kind {
            StmtKind::Block(statements) => statements.as_slice(),
            _ => return false,
        };
        if statements.len() != 2 {
            return false;
        }

        let StmtKind::Assign { lhs, rhs } = &statements[0].kind else {
            return false;
        };
        let ExprKind::Var(target_name) = &lhs.kind else {
            return false;
        };
        let Some(target_idx) = self.local_slot(target_name) else {
            return false;
        };

        let ExprKind::BinOp(add_left, BinaryOp::Add, add_right) = &rhs.kind else {
            return false;
        };
        let plan = match &add_left.kind {
            ExprKind::Var(name) if name == target_name => self.extract_scaled_local(add_right),
            _ => match &add_right.kind {
                ExprKind::Var(name) if name == target_name => self.extract_scaled_local(add_left),
                _ => None,
            },
        };
        let Some((source_idx, mul, div)) = plan else {
            return false;
        };
        if source_idx != index_idx {
            return false;
        }

        let step_matches = match &statements[1].kind {
            StmtKind::Expr(expr) => matches!(
                &expr.kind,
                ExprKind::PostInc(name) if self.local_slot(name) == Some(index_idx)
            ),
            _ => false,
        };
        if !step_matches {
            return false;
        }

        self.emit(
            stmt.location.clone(),
            OpCode::CountedScaledLoop(index_idx, limit_operand, compare_op, target_idx, mul, div),
        );
        true
    }

    fn try_compile_counted_random_loop(&mut self, stmt: &Stmt, cond: &Expr, body: &Stmt) -> bool {
        if !self.is_func {
            return false;
        }

        let ExprKind::BinOp(left, op, right) = &cond.kind else {
            return false;
        };
        let compare_op = match op {
            BinaryOp::Lt => CompareOp::Lt,
            BinaryOp::Lte => CompareOp::Lte,
            _ => return false,
        };
        let ExprKind::Var(index_name) = &left.kind else {
            return false;
        };
        let Some(index_idx) = self.local_slot(index_name) else {
            return false;
        };
        let Some(limit_operand) = self.compare_operand(right) else {
            return false;
        };

        let statements = match &body.kind {
            StmtKind::Block(statements) => statements.as_slice(),
            _ => return false,
        };
        if statements.len() != 2 {
            return false;
        }

        let StmtKind::Assign { lhs, rhs } = &statements[0].kind else {
            return false;
        };
        let ExprKind::Var(target_name) = &lhs.kind else {
            return false;
        };
        let Some(target_idx) = self.local_slot(target_name) else {
            return false;
        };

        let ExprKind::BinOp(add_left, BinaryOp::Add, add_right) = &rhs.kind else {
            return false;
        };
        let random_call = match &add_left.kind {
            ExprKind::Var(name) if name == target_name => Self::extract_random_call(add_right),
            _ => match &add_right.kind {
                ExprKind::Var(name) if name == target_name => Self::extract_random_call(add_left),
                _ => None,
            },
        };
        let Some((min_operand, max_operand)) = random_call
            .and_then(|(min, max)| Some((self.compare_operand(min)?, self.compare_operand(max)?)))
        else {
            return false;
        };

        let step_matches = match &statements[1].kind {
            StmtKind::Expr(expr) => matches!(
                &expr.kind,
                ExprKind::PostInc(name) if self.local_slot(name) == Some(index_idx)
            ),
            _ => false,
        };
        if !step_matches {
            return false;
        }

        self.emit(
            stmt.location.clone(),
            OpCode::CountedRandomLoop(
                index_idx,
                limit_operand,
                compare_op,
                target_idx,
                min_operand,
                max_operand,
            ),
        );
        true
    }

    fn extract_random_call(expr: &Expr) -> Option<(&Expr, &Expr)> {
        let ExprKind::Call(callee, args) = &expr.kind else {
            return None;
        };
        let ExprKind::Var(name) = &callee.kind else {
            return None;
        };
        if name != "random" && name != "__random" {
            return None;
        }
        if args.len() != 2 {
            return None;
        }
        Some((&args[0], &args[1]))
    }

    fn extract_scaled_local(&self, expr: &Expr) -> Option<(usize, i64, i64)> {
        match &expr.kind {
            ExprKind::Var(name) => self.local_slot(name).map(|idx| (idx, 1, 1)),
            ExprKind::BinOp(left, BinaryOp::Mul, right) => {
                if let ExprKind::Literal(Literal::Int(factor)) = &left.kind {
                    let (idx, mul, div) = self.extract_scaled_local(right)?;
                    Some((idx, mul.checked_mul(*factor)?, div))
                } else if let ExprKind::Literal(Literal::Int(factor)) = &right.kind {
                    let (idx, mul, div) = self.extract_scaled_local(left)?;
                    Some((idx, mul.checked_mul(*factor)?, div))
                } else {
                    None
                }
            }
            ExprKind::BinOp(left, BinaryOp::Div, right) => {
                let ExprKind::Literal(Literal::Int(divisor)) = &right.kind else {
                    return None;
                };
                if *divisor == 0 {
                    return None;
                }
                let (idx, mul, div) = self.extract_scaled_local(left)?;
                Some((idx, mul, div.checked_mul(*divisor)?))
            }
            _ => None,
        }
    }

    fn local_slot(&self, name: &str) -> Option<usize> {
        if self.is_func {
            self.locals.iter().rposition(|local| local == name)
        } else {
            None
        }
    }

    fn compare_operand(&self, expr: &Expr) -> Option<CompareOperand> {
        match &expr.kind {
            ExprKind::Var(name) => self.local_slot(name).map(CompareOperand::Local),
            ExprKind::Literal(Literal::Int(value)) => Some(CompareOperand::Int(*value)),
            ExprKind::Literal(Literal::Float(value)) => Some(CompareOperand::Float(*value)),
            _ => None,
        }
    }

    fn compare_op(op: BinaryOp) -> Option<CompareOp> {
        match op {
            BinaryOp::Eq => Some(CompareOp::Eq),
            BinaryOp::Neq => Some(CompareOp::Neq),
            BinaryOp::Lt => Some(CompareOp::Lt),
            BinaryOp::Gt => Some(CompareOp::Gt),
            BinaryOp::Lte => Some(CompareOp::Lte),
            BinaryOp::Gte => Some(CompareOp::Gte),
            _ => None,
        }
    }

    fn swap_compare_op(op: CompareOp) -> CompareOp {
        match op {
            CompareOp::Eq => CompareOp::Eq,
            CompareOp::Neq => CompareOp::Neq,
            CompareOp::Lt => CompareOp::Gt,
            CompareOp::Gt => CompareOp::Lt,
            CompareOp::Lte => CompareOp::Gte,
            CompareOp::Gte => CompareOp::Lte,
        }
    }

    fn expr_produces_bool(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Literal(Literal::Bool(_)) => true,
            ExprKind::UnOp(UnaryOp::Not, _) => true,
            ExprKind::BinOp(_, op, _) => matches!(
                op,
                BinaryOp::Eq
                    | BinaryOp::Neq
                    | BinaryOp::Lt
                    | BinaryOp::Gt
                    | BinaryOp::Lte
                    | BinaryOp::Gte
                    | BinaryOp::And
                    | BinaryOp::Or
            ),
            _ => false,
        }
    }

    fn builtin_names() -> &'static [&'static str] {
        &[
            "cout",
            "dbg",
            "flush",
            "wait",
            "cin",
            "stringin",
            "intin",
            "floatin",
            "quit",
            "exit",
            "sin",
            "cos",
            "int",
            "float",
            "__abs",
            "__round",
            "__floor",
            "__ceil",
            "__sqrt",
            "__pow",
            "__min",
            "__max",
            "__clamp",
            "__random",
            "__seed_random",
            "__float_bits",
            "__bits_float",
            "__get_env",
            "__get_os",
            "__set_os",
            "__get_time",
            "__raylib_draw_visible_tiles",
            "__file_read",
            "__file_write",
            "__file_append",
            "__file_exists",
            "__file_delete",
            "__cls",
        ]
    }

    fn fold_expr(expr: &Expr) -> Option<Literal> {
        match &expr.kind {
            ExprKind::Literal(literal) => Some(literal.clone()),
            ExprKind::UnOp(op, value) => {
                let value = Self::fold_expr(value)?;
                match (op, value) {
                    (UnaryOp::Not, Literal::Bool(value)) => Some(Literal::Bool(!value)),
                    (UnaryOp::Neg, Literal::Int(value)) => Some(Literal::Int(-value)),
                    (UnaryOp::Neg, Literal::Float(value)) => Some(Literal::Float(-value)),
                    _ => None,
                }
            }
            ExprKind::BinOp(left, op, right) => {
                let left = Self::fold_expr(left)?;
                let right = Self::fold_expr(right)?;
                Self::fold_binary(op, left, right)
            }
            _ => None,
        }
    }

    fn fold_binary(op: &BinaryOp, left: Literal, right: Literal) -> Option<Literal> {
        match op {
            BinaryOp::Add => match (left, right) {
                (Literal::Int(a), Literal::Int(b)) => Some(Literal::Int(a + b)),
                (Literal::Float(a), Literal::Float(b)) => Some(Literal::Float(a + b)),
                (Literal::Float(a), Literal::Int(b)) => Some(Literal::Float(a + b as f64)),
                (Literal::Int(a), Literal::Float(b)) => Some(Literal::Float(a as f64 + b)),
                (Literal::String(a), Literal::String(b)) => {
                    Some(Literal::String(format!("{a}{b}")))
                }
                _ => None,
            },
            BinaryOp::Sub => match (left, right) {
                (Literal::Int(a), Literal::Int(b)) => Some(Literal::Int(a - b)),
                (Literal::Float(a), Literal::Float(b)) => Some(Literal::Float(a - b)),
                (Literal::Float(a), Literal::Int(b)) => Some(Literal::Float(a - b as f64)),
                (Literal::Int(a), Literal::Float(b)) => Some(Literal::Float(a as f64 - b)),
                _ => None,
            },
            BinaryOp::Mul => match (left, right) {
                (Literal::Int(a), Literal::Int(b)) => Some(Literal::Int(a * b)),
                (Literal::Float(a), Literal::Float(b)) => Some(Literal::Float(a * b)),
                (Literal::Float(a), Literal::Int(b)) => Some(Literal::Float(a * b as f64)),
                (Literal::Int(a), Literal::Float(b)) => Some(Literal::Float(a as f64 * b)),
                _ => None,
            },
            BinaryOp::Div => match (left, right) {
                (Literal::Int(a), Literal::Int(b)) if b != 0 => Some(Literal::Int(a / b)),
                (Literal::Float(a), Literal::Float(b)) if b != 0.0 => Some(Literal::Float(a / b)),
                (Literal::Float(a), Literal::Int(b)) if b != 0 => {
                    Some(Literal::Float(a / b as f64))
                }
                (Literal::Int(a), Literal::Float(b)) if b != 0.0 => {
                    Some(Literal::Float(a as f64 / b))
                }
                _ => None,
            },
            BinaryOp::Mod => match (left, right) {
                (Literal::Int(a), Literal::Int(b)) if b != 0 => Some(Literal::Int(a % b)),
                _ => None,
            },
            BinaryOp::Pow => match (left, right) {
                (Literal::Int(a), Literal::Int(b)) if b >= 0 => Some(Literal::Int(a.pow(b as u32))),
                (Literal::Float(a), Literal::Float(b)) => Some(Literal::Float(a.powf(b))),
                (Literal::Float(a), Literal::Int(b)) => Some(Literal::Float(a.powf(b as f64))),
                (Literal::Int(a), Literal::Float(b)) => Some(Literal::Float((a as f64).powf(b))),
                _ => None,
            },
            BinaryOp::Eq => Some(Literal::Bool(Self::literal_eq(&left, &right))),
            BinaryOp::Neq => Some(Literal::Bool(!Self::literal_eq(&left, &right))),
            BinaryOp::Lt => Self::fold_compare(left, right, |a, b| a < b),
            BinaryOp::Gt => Self::fold_compare(left, right, |a, b| a > b),
            BinaryOp::Lte => Self::fold_compare(left, right, |a, b| a <= b),
            BinaryOp::Gte => Self::fold_compare(left, right, |a, b| a >= b),
            BinaryOp::And => match (left, right) {
                (Literal::Bool(a), Literal::Bool(b)) => Some(Literal::Bool(a && b)),
                _ => None,
            },
            BinaryOp::Or => match (left, right) {
                (Literal::Bool(a), Literal::Bool(b)) => Some(Literal::Bool(a || b)),
                _ => None,
            },
        }
    }

    fn fold_compare<F>(left: Literal, right: Literal, cmp: F) -> Option<Literal>
    where
        F: Fn(f64, f64) -> bool,
    {
        let left = Self::literal_number(left)?;
        let right = Self::literal_number(right)?;
        Some(Literal::Bool(cmp(left, right)))
    }

    fn literal_number(literal: Literal) -> Option<f64> {
        match literal {
            Literal::Int(value) => Some(value as f64),
            Literal::Float(value) => Some(value),
            _ => None,
        }
    }

    fn literal_eq(left: &Literal, right: &Literal) -> bool {
        match (left, right) {
            (Literal::Null, Literal::Null) => true,
            (Literal::Bool(a), Literal::Bool(b)) => a == b,
            (Literal::Int(a), Literal::Int(b)) => a == b,
            (Literal::Float(a), Literal::Float(b)) => a == b,
            (Literal::Int(a), Literal::Float(b)) => *a as f64 == *b,
            (Literal::Float(a), Literal::Int(b)) => *a == *b as f64,
            (Literal::String(a), Literal::String(b)) => a == b,
            _ => false,
        }
    }
}
