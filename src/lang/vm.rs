use std::cell::RefCell;
use std::collections::HashMap;
use std::env;
use std::ffi::CString;
use std::fmt::Write as FmtWrite;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use libloading::Library;

use crate::lang::bytecode::{CompareOp, CompareOperand, Instruction, OpCode};
use crate::lang::common::SourceLocation;
use crate::lang::jit::JitEngine;
use crate::lang::types::{
    DictKey, EnumTemplate, ExternFuncHandle, FilterType, FloatWidth, IntWidth, Literal,
    StructTemplate, TypedArray, TypedDict, Value, ZType,
};

#[derive(Clone)]
struct FunctionDef {
    arity: usize,
    local_count: usize,
    body: Rc<Vec<Instruction>>,
}

enum CallDispatch {
    Return(Value),
    EnterFunction(String, FunctionDef),
}

#[derive(Clone)]
struct Binding {
    value: Value,
    ty: ZType,
    mutable: bool,
}

#[derive(Clone)]
struct CallFrame {
    ret_pc: usize,
    caller_function: String,
    call_site: SourceLocation,
    locals: Vec<Binding>,
    bytecode: Rc<Vec<Instruction>>,
}

#[derive(Default)]
struct OwnedFfiArgs {
    strings: Vec<CString>,
    buffers: Vec<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ExternReturnKind {
    Void,
    Bool,
    Float,
    Ptr,
    Int,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ExternSymbolKey {
    lib: String,
    name: String,
    kind: ExternReturnKind,
}

#[derive(Clone, Copy)]
enum CachedExternSymbol {
    Void(unsafe extern "C" fn(...)),
    Bool(unsafe extern "C" fn(...) -> i32),
    Float(unsafe extern "C" fn(...) -> f64),
    Ptr(unsafe extern "C" fn(...) -> usize),
    Int(unsafe extern "C" fn(...) -> i64),
}

type FastDrawTextureRegionIFn =
    unsafe extern "C" fn(usize, i32, i32, i32, i32, i32, i32, i32, i32, i32);

const RAYLIB_BRIDGE_LIB: &str = "../lib/zito_raylib_bridge.dll";

const TILE_MASK_TO_SPRITE_FAST: [i32; 256] = [
    15, 15, 14, 14, 15, 15, 14, 14, 11, 11, 34, 10, 11, 11, 34, 10, 3, 3, 19, 19, 3, 3, 2, 2, 7, 7,
    39, 24, 7, 7, 29, 6, 15, 15, 14, 14, 15, 15, 14, 14, 11, 11, 34, 10, 11, 11, 34, 10, 3, 3, 19,
    19, 3, 3, 2, 2, 7, 7, 39, 24, 7, 7, 29, 6, 12, 12, 13, 13, 12, 12, 13, 13, 31, 31, 35, 32, 31,
    31, 35, 32, 16, 16, 20, 20, 16, 16, 17, 17, 36, 36, 40, 46, 36, 36, 44, 37, 12, 12, 13, 13, 12,
    12, 13, 13, 8, 8, 33, 9, 8, 8, 33, 9, 16, 16, 20, 20, 16, 16, 17, 17, 21, 21, 45, 25, 21, 21,
    42, 22, 15, 15, 14, 14, 15, 15, 14, 14, 11, 11, 34, 10, 11, 11, 34, 10, 3, 3, 19, 19, 3, 3, 2,
    2, 7, 7, 39, 24, 7, 7, 29, 6, 15, 15, 14, 14, 15, 15, 14, 14, 11, 11, 34, 10, 11, 11, 34, 10,
    3, 3, 19, 19, 3, 3, 2, 2, 7, 7, 39, 24, 7, 7, 29, 6, 12, 12, 13, 13, 12, 12, 13, 13, 31, 31,
    35, 32, 31, 31, 35, 32, 0, 0, 18, 18, 0, 0, 1, 1, 26, 26, 43, 41, 26, 26, 30, 27, 12, 12, 13,
    13, 12, 12, 13, 13, 8, 8, 33, 9, 8, 8, 33, 9, 0, 0, 18, 18, 0, 0, 1, 1, 4, 4, 38, 23, 4, 4, 28,
    5,
];

const TILE_SPRITE_COORDS_FAST: [(i32, i32); 47] = [
    (0, 0),
    (0, 16),
    (0, 32),
    (0, 48),
    (16, 0),
    (16, 16),
    (16, 32),
    (16, 48),
    (32, 0),
    (32, 16),
    (32, 32),
    (32, 48),
    (48, 0),
    (48, 16),
    (48, 32),
    (48, 48),
    (64, 0),
    (64, 16),
    (64, 32),
    (64, 48),
    (64, 64),
    (80, 0),
    (80, 16),
    (80, 32),
    (80, 48),
    (80, 64),
    (96, 0),
    (96, 16),
    (96, 32),
    (96, 48),
    (96, 64),
    (112, 0),
    (112, 16),
    (112, 32),
    (112, 48),
    (112, 64),
    (128, 0),
    (128, 16),
    (128, 32),
    (128, 48),
    (128, 64),
    (144, 0),
    (144, 16),
    (144, 32),
    (144, 48),
    (160, 32),
    (160, 48),
];

pub struct VM {
    stack: Vec<Value>,
    stdout_buffer: Vec<u8>,
    globals: HashMap<String, Binding>,
    global_aliases: HashMap<String, String>,
    funcs: HashMap<String, FunctionDef>,
    struct_templates: HashMap<String, StructTemplate>,
    enum_templates: HashMap<String, EnumTemplate>,
    catch_stack: Vec<(usize, usize, usize)>,
    ffi_libs: HashMap<String, Rc<Library>>,
    ffi_symbols: HashMap<ExternSymbolKey, CachedExternSymbol>,
    raylib_draw_texture_region_i: Option<FastDrawTextureRegionIFn>,
    frames: Vec<CallFrame>,
    random_seed: u64,
    os_name: String,
    app_dir: Option<PathBuf>,
    embedded_lib_dir: Option<PathBuf>,
    jit: JitEngine,
}

impl VM {
    pub fn new() -> Self {
        Self::with_runtime_paths(None, None)
    }

    pub fn with_runtime_paths(app_dir: Option<PathBuf>, embedded_lib_dir: Option<PathBuf>) -> Self {
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0xC0FFEE);
        Self {
            stack: Vec::new(),
            stdout_buffer: Vec::with_capacity(64 * 1024),
            globals: HashMap::new(),
            global_aliases: HashMap::new(),
            funcs: HashMap::new(),
            struct_templates: HashMap::new(),
            enum_templates: HashMap::new(),
            catch_stack: Vec::new(),
            ffi_libs: HashMap::new(),
            ffi_symbols: HashMap::new(),
            raylib_draw_texture_region_i: None,
            frames: Vec::new(),
            random_seed: seed,
            os_name: env::consts::OS.to_string(),
            app_dir,
            embedded_lib_dir,
            jit: JitEngine::new(),
        }
    }

    pub fn run(&mut self, initial_bytecode: &[Instruction]) {
        let mut pc = 0usize;
        let mut current_bytecode = Rc::new(initial_bytecode.to_vec());
        let mut locals: Vec<Binding> = Vec::new();
        let mut current_function = "<root>".to_string();

        while pc < current_bytecode.len() {
            let location = current_bytecode[pc].location.clone();

            macro_rules! throw {
                ($msg:expr) => {{
                    let _ = self.flush_stdout();
                    let rendered = self.build_runtime_error($msg, &location, &current_function);
                    if let Some((catch_pc, stack_depth, frame_depth)) = self.catch_stack.pop() {
                        self.stack.truncate(stack_depth);
                        self.stack.push(Value::String(rendered));
                        while self.frames.len() > frame_depth {
                            if let Some(frame) = self.frames.pop() {
                                current_bytecode = frame.bytecode;
                                locals = frame.locals;
                                current_function = frame.caller_function;
                            }
                        }
                        pc = catch_pc;
                        continue;
                    }
                    eprintln!("{rendered}");
                    std::process::exit(1);
                }};
            }

            match &current_bytecode[pc].opcode {
                OpCode::TryStart(catch_pc) => {
                    self.catch_stack
                        .push((*catch_pc, self.stack.len(), self.frames.len()));
                }
                OpCode::TryEnd => {
                    self.catch_stack.pop();
                }
                OpCode::Throw => {
                    let error = self.pop_value(&location, "Missing error to throw");
                    throw!(&error.to_string(false));
                }
                OpCode::DefExtern(lib, original_name, alias, params, return_type) => {
                    self.globals.insert(
                        alias.clone(),
                        Binding {
                            value: Value::ExternFunc(ExternFuncHandle {
                                lib: lib.clone(),
                                original_name: original_name.clone(),
                                alias: alias.clone(),
                                params: params.clone(),
                                return_type: return_type.clone(),
                            }),
                            ty: ZType::Any,
                            mutable: false,
                        },
                    );
                }
                OpCode::Push(literal) => {
                    self.stack.push(self.literal_to_value(literal.clone()));
                }
                OpCode::Pop => {
                    self.stack.pop();
                }
                OpCode::Dup => {
                    let value = self.stack.last().cloned().unwrap_or_else(|| Value::Null);
                    self.stack.push(value);
                }
                OpCode::ToBool => {
                    let value = self.pop_value(&location, "Missing operand");
                    self.stack.push(Value::Bool(value.truthy()));
                }
                OpCode::DefStruct(template) => {
                    self.struct_templates
                        .insert(template.name.clone(), template.clone());
                    self.globals.insert(
                        template.name.clone(),
                        Binding {
                            value: Value::StructType(template.name.clone()),
                            ty: ZType::Named(template.name.clone()),
                            mutable: false,
                        },
                    );
                }
                OpCode::DefEnum(template) => {
                    self.enum_templates
                        .insert(template.name.clone(), template.clone());
                    self.globals.insert(
                        template.name.clone(),
                        Binding {
                            value: Value::EnumType(template.name.clone()),
                            ty: ZType::Named(template.name.clone()),
                            mutable: false,
                        },
                    );
                }
                OpCode::DefUnit(name) => {
                    self.globals.insert(
                        name.clone(),
                        Binding {
                            value: Value::Unit(name.clone()),
                            ty: ZType::Any,
                            mutable: false,
                        },
                    );
                }
                OpCode::AliasGlobal(alias, target) => {
                    self.global_aliases.insert(alias.clone(), target.clone());
                }
                OpCode::DefFunc(name, arity, local_count, body) => {
                    self.funcs.insert(
                        name.clone(),
                        FunctionDef {
                            arity: *arity,
                            local_count: *local_count,
                            body: Rc::new(body.clone()),
                        },
                    );
                    self.globals.insert(
                        name.clone(),
                        Binding {
                            value: Value::Func(name.clone()),
                            ty: ZType::Any,
                            mutable: false,
                        },
                    );
                }
                OpCode::CallMain => {
                    if let Some(Binding {
                        value: Value::Func(name),
                        ..
                    }) = self.lookup_global("main")
                    {
                        if let Some(function) = self.funcs.get(&name).cloned() {
                            self.frames.push(CallFrame {
                                ret_pc: pc,
                                caller_function: current_function.clone(),
                                call_site: location.clone(),
                                locals: std::mem::take(&mut locals),
                                bytecode: Rc::clone(&current_bytecode),
                            });
                            current_bytecode = function.body;
                            current_function = name;
                            pc = 0;
                            locals = vec![
                                Binding {
                                    value: Value::Null,
                                    ty: ZType::Any,
                                    mutable: true,
                                };
                                function.local_count
                            ];
                            continue;
                        }
                    }
                    throw!("Function 'main' not found");
                }
                OpCode::Call(argc) => {
                    let function_value = self.pop_value(&location, "Expected callable value");
                    let mut args = Vec::with_capacity(*argc);
                    for _ in 0..*argc {
                        args.push(self.pop_value(&location, "Missing function argument"));
                    }
                    args.reverse();

                    match self.invoke_callable(function_value, &args, &location) {
                        Ok(CallDispatch::Return(value)) => {
                            self.stack.push(value);
                        }
                        Ok(CallDispatch::EnterFunction(name, function)) => {
                            for arg in args {
                                self.stack.push(arg);
                            }
                            self.frames.push(CallFrame {
                                ret_pc: pc,
                                caller_function: current_function.clone(),
                                call_site: location.clone(),
                                locals: std::mem::take(&mut locals),
                                bytecode: Rc::clone(&current_bytecode),
                            });
                            current_bytecode = function.body;
                            current_function = name;
                            locals = vec![
                                Binding {
                                    value: Value::Null,
                                    ty: ZType::Any,
                                    mutable: true,
                                };
                                function.local_count
                            ];
                            pc = 0;
                            continue;
                        }
                        Err(message) => throw!(&message),
                    }
                }
                OpCode::Ret => {
                    if let Some(frame) = self.frames.pop() {
                        pc = frame.ret_pc;
                        current_bytecode = frame.bytecode;
                        locals = frame.locals;
                        current_function = frame.caller_function;
                    } else {
                        break;
                    }
                }
                OpCode::CallMethod(name, argc) => {
                    let mut args = Vec::with_capacity(*argc);
                    for _ in 0..*argc {
                        args.push(self.pop_value(&location, "Missing method argument"));
                    }
                    args.reverse();
                    let object = self.pop_value(&location, "Missing method receiver");

                    match self.call_method(object, name, &args, &location) {
                        Ok(CallDispatch::Return(value)) => self.stack.push(value),
                        Ok(CallDispatch::EnterFunction(name, function)) => {
                            for arg in args {
                                self.stack.push(arg);
                            }
                            self.frames.push(CallFrame {
                                ret_pc: pc,
                                caller_function: current_function.clone(),
                                call_site: location.clone(),
                                locals: std::mem::take(&mut locals),
                                bytecode: Rc::clone(&current_bytecode),
                            });
                            current_bytecode = function.body;
                            current_function = name;
                            locals = vec![
                                Binding {
                                    value: Value::Null,
                                    ty: ZType::Any,
                                    mutable: true,
                                };
                                function.local_count
                            ];
                            pc = 0;
                            continue;
                        }
                        Err(message) => throw!(&message),
                    }
                }
                OpCode::DefLocal(index, ty, mutable) => {
                    let mut value = self.pop_value(&location, "Missing local initializer");
                    if value == Value::Null {
                        value = match self.default_value_for_type(&ty) {
                            Ok(value) => value,
                            Err(message) => throw!(&message),
                        };
                    }
                    let ty = self.resolve_decl_type(&value, ty);
                    value = match self.coerce_if_needed(value, &ty) {
                        Ok(value) => value,
                        Err(message) => throw!(&message),
                    };
                    if !value.matches_type(&ty) {
                        throw!(&format!(
                            "Type mismatch on local definition for slot {index}"
                        ));
                    }
                    locals[*index] = Binding {
                        value,
                        ty,
                        mutable: *mutable,
                    };
                }
                OpCode::LocalAddAssign(index) => {
                    let rhs = self.pop_value(&location, "Missing rhs");
                    if let Err(message) =
                        self.apply_local_binary_assign(&mut locals, *index, rhs, "add")
                    {
                        throw!(&message);
                    }
                }
                OpCode::LocalSubAssign(index) => {
                    let rhs = self.pop_value(&location, "Missing rhs");
                    if let Err(message) =
                        self.apply_local_binary_assign(&mut locals, *index, rhs, "sub")
                    {
                        throw!(&message);
                    }
                }
                OpCode::LocalMulAssign(index) => {
                    let rhs = self.pop_value(&location, "Missing rhs");
                    if let Err(message) =
                        self.apply_local_binary_assign(&mut locals, *index, rhs, "mul")
                    {
                        throw!(&message);
                    }
                }
                OpCode::LocalDivAssign(index) => {
                    let rhs = self.pop_value(&location, "Missing rhs");
                    if let Err(message) =
                        self.apply_local_binary_assign(&mut locals, *index, rhs, "div")
                    {
                        throw!(&message);
                    }
                }
                OpCode::LocalModAssign(index) => {
                    let rhs = self.pop_value(&location, "Missing rhs");
                    if let Err(message) =
                        self.apply_local_binary_assign(&mut locals, *index, rhs, "mod")
                    {
                        throw!(&message);
                    }
                }
                OpCode::PostIncLocal(index) => match self.adjust_local(&mut locals, *index, 1) {
                    Ok(value) => self.stack.push(value),
                    Err(message) => throw!(&message),
                },
                OpCode::PostDecLocal(index) => match self.adjust_local(&mut locals, *index, -1) {
                    Ok(value) => self.stack.push(value),
                    Err(message) => throw!(&message),
                },
                OpCode::IncLocal(index) => {
                    if let Err(message) = self.step_local(&mut locals, *index, 1) {
                        throw!(&message);
                    }
                }
                OpCode::DecLocal(index) => {
                    if let Err(message) = self.step_local(&mut locals, *index, -1) {
                        throw!(&message);
                    }
                }
                OpCode::LocalAddScaledLocal(target, source, mul, div) => {
                    if let Err(message) =
                        self.apply_local_scaled_add(&mut locals, *target, *source, *mul, *div)
                    {
                        throw!(&message);
                    }
                }
                OpCode::CountedScaledLoop(index, limit, compare, target, mul, div) => {
                    if let Err(message) = self.run_counted_scaled_loop(
                        &mut locals,
                        *index,
                        limit,
                        *compare,
                        *target,
                        *mul,
                        *div,
                    ) {
                        throw!(&message);
                    }
                }
                OpCode::CountedRandomLoop(index, limit, compare, target, min, max) => {
                    if let Err(message) = self.run_counted_random_loop(
                        &mut locals,
                        *index,
                        limit,
                        *compare,
                        *target,
                        min,
                        max,
                    ) {
                        throw!(&message);
                    }
                }
                OpCode::StoreLocal(index) => {
                    let mut value = self.pop_value(&location, "Missing local value");
                    let ty = locals
                        .get(*index)
                        .map(|binding| binding.ty.clone())
                        .unwrap_or(ZType::Any);
                    if let Some(binding) = locals.get(*index) {
                        if !binding.mutable {
                            throw!(&format!("Cannot assign to const local slot {index}"));
                        }
                    }
                    value = match self.coerce_if_needed(value, &ty) {
                        Ok(value) => value,
                        Err(message) => throw!(&message),
                    };
                    if !value.matches_type(&ty) {
                        throw!(&format!("Type mismatch on local store for slot {index}"));
                    }
                    locals[*index].value = value;
                }
                OpCode::LoadLocal(index) => {
                    let value = locals
                        .get(*index)
                        .map(|binding| binding.value.clone())
                        .unwrap_or(Value::Null);
                    self.stack.push(value);
                }
                OpCode::DefGlobal(name, ty, mutable) => {
                    let mut value = self.pop_value(&location, "Missing global initializer");
                    if value == Value::Null {
                        value = match self.default_value_for_type(&ty) {
                            Ok(value) => value,
                            Err(message) => throw!(&message),
                        };
                    }
                    let binding_ty = self.resolve_decl_type(&value, ty);
                    value = match self.coerce_if_needed(value, &binding_ty) {
                        Ok(value) => value,
                        Err(message) => throw!(&message),
                    };
                    if !value.matches_type(&binding_ty) {
                        throw!(&format!("Type mismatch on global '{name}'"));
                    }
                    self.globals.insert(
                        name.clone(),
                        Binding {
                            value,
                            ty: binding_ty,
                            mutable: *mutable,
                        },
                    );
                }
                OpCode::StoreGlobal(name) => {
                    let binding_name = self.resolve_global_alias(name);
                    let mut value = self.pop_value(&location, "Missing global value");
                    if let Some(binding) = self.globals.get(&binding_name).cloned() {
                        if !binding.mutable {
                            throw!(&format!("Cannot assign to const global '{name}'"));
                        }
                        value = match self.coerce_if_needed(value, &binding.ty) {
                            Ok(value) => value,
                            Err(message) => throw!(&message),
                        };
                        if !value.matches_type(&binding.ty) {
                            throw!(&format!("Type mismatch on store for global '{name}'"));
                        }
                        self.globals.insert(
                            binding_name,
                            Binding {
                                value,
                                ty: binding.ty,
                                mutable: binding.mutable,
                            },
                        );
                    } else {
                        let ty = self.resolve_decl_type(&value, &ZType::Any);
                        self.globals.insert(
                            binding_name,
                            Binding {
                                value,
                                ty,
                                mutable: true,
                            },
                        );
                    }
                }
                OpCode::LoadGlobal(name) => {
                    let value = self
                        .lookup_global(name)
                        .map(|binding| binding.value)
                        .unwrap_or(Value::Null);
                    self.stack.push(value);
                }
                OpCode::LoadProp(property) => {
                    let object = self.pop_value(&location, "Missing struct value");
                    match object {
                        Value::Struct(_, fields) => {
                            let value = fields
                                .borrow()
                                .get(property.as_str())
                                .cloned()
                                .unwrap_or(Value::Null);
                            self.stack.push(value);
                        }
                        Value::Unit(unit) => {
                            let key = format!("{unit}::{property}");
                            let value = self
                                .lookup_global(&key)
                                .map(|binding| binding.value)
                                .unwrap_or(Value::Null);
                            self.stack.push(value);
                        }
                        Value::EnumType(name) => {
                            self.stack
                                .push(Value::EnumVariantCtor(name, property.clone()));
                        }
                        _ => throw!("Property access is only supported on structs"),
                    }
                }
                OpCode::StoreProp(property) => {
                    let value = self.pop_value(&location, "Missing property value");
                    let object = self.pop_value(&location, "Missing property target");
                    match object {
                        Value::Struct(name, fields) => {
                            if let Some(template) = self.struct_templates.get(&name) {
                                if let Some(field_ty) = template.field_type(&property) {
                                    let coerced = match self.coerce_if_needed(value, field_ty) {
                                        Ok(value) => value,
                                        Err(message) => throw!(&message),
                                    };
                                    if !coerced.matches_type(field_ty) {
                                        throw!(&format!(
                                            "Type mismatch for field '{property}' in struct '{name}'"
                                        ));
                                    }
                                    fields.borrow_mut().insert(property.clone(), coerced);
                                } else {
                                    fields.borrow_mut().insert(property.clone(), value);
                                }
                            } else {
                                fields.borrow_mut().insert(property.clone(), value);
                            }
                        }
                        _ => throw!("Property assignment is only supported on structs"),
                    }
                }
                OpCode::MakeArray(count) => {
                    let mut items = Vec::with_capacity(*count);
                    for _ in 0..*count {
                        items.push(self.pop_value(&location, "Missing array item"));
                    }
                    items.reverse();
                    self.stack
                        .push(Value::Array(Rc::new(RefCell::new(TypedArray {
                            element_type: self.infer_array_element_type(&items),
                            items,
                        }))));
                }
                OpCode::MakeDict(count) => {
                    let mut items = HashMap::with_capacity(*count);
                    let mut keys = Vec::with_capacity(*count);
                    let mut values = Vec::with_capacity(*count);
                    for _ in 0..*count {
                        let value = self.pop_value(&location, "Missing dictionary value");
                        let key = self.pop_value(&location, "Missing dictionary key");
                        let Some(dict_key) = DictKey::from_value(&key) else {
                            throw!("Unsupported dictionary key type");
                        };
                        keys.push(key);
                        values.push(value.clone());
                        items.insert(dict_key, value);
                    }
                    self.stack.push(Value::Dict(Rc::new(RefCell::new(TypedDict {
                        key_type: self.infer_dict_key_type(&keys),
                        value_type: self.infer_dict_value_type(&values),
                        items,
                    }))));
                }
                OpCode::LoadElem => match self.load_element(&location) {
                    Ok(value) => self.stack.push(value),
                    Err(message) => throw!(&message),
                },
                OpCode::StoreElem => {
                    if let Err(message) = self.store_element(&location) {
                        throw!(&message);
                    }
                }
                OpCode::CallBuiltin(name, argc) => {
                    let mut args = Vec::with_capacity(*argc);
                    for _ in 0..*argc {
                        args.push(self.pop_value(&location, "Missing builtin argument"));
                    }
                    args.reverse();
                    match self.call_builtin(name, &args, &location) {
                        Ok(value) => self.stack.push(value),
                        Err(message) => throw!(&message),
                    }
                }
                OpCode::Add => match self.binary_add(&location) {
                    Ok(value) => self.stack.push(value),
                    Err(message) => throw!(&message),
                },
                OpCode::Sub => match self.binary_numeric(&location, "sub", |a, b| a - b) {
                    Ok(value) => self.stack.push(value),
                    Err(message) => throw!(&message),
                },
                OpCode::Mul => match self.binary_numeric(&location, "mul", |a, b| a * b) {
                    Ok(value) => self.stack.push(value),
                    Err(message) => throw!(&message),
                },
                OpCode::Div => match self.binary_div(&location) {
                    Ok(value) => self.stack.push(value),
                    Err(message) => throw!(&message),
                },
                OpCode::Mod => match self.binary_mod(&location) {
                    Ok(value) => self.stack.push(value),
                    Err(message) => throw!(&message),
                },
                OpCode::Pow => match self.binary_pow(&location) {
                    Ok(value) => self.stack.push(value),
                    Err(message) => throw!(&message),
                },
                OpCode::Eq => {
                    let right = self.pop_value(&location, "Missing rhs");
                    let left = self.pop_value(&location, "Missing lhs");
                    self.stack.push(Value::Bool(left == right));
                }
                OpCode::Neq => {
                    let right = self.pop_value(&location, "Missing rhs");
                    let left = self.pop_value(&location, "Missing lhs");
                    self.stack.push(Value::Bool(left != right));
                }
                OpCode::Lt => match self.compare_values(CompareOp::Lt) {
                    Ok(value) => self.stack.push(Value::Bool(value)),
                    Err(message) => throw!(&message),
                },
                OpCode::Gt => match self.compare_values(CompareOp::Gt) {
                    Ok(value) => self.stack.push(Value::Bool(value)),
                    Err(message) => throw!(&message),
                },
                OpCode::Lte => match self.compare_values(CompareOp::Lte) {
                    Ok(value) => self.stack.push(Value::Bool(value)),
                    Err(message) => throw!(&message),
                },
                OpCode::Gte => match self.compare_values(CompareOp::Gte) {
                    Ok(value) => self.stack.push(Value::Bool(value)),
                    Err(message) => throw!(&message),
                },
                OpCode::And => {
                    let right = self.pop_value(&location, "Missing rhs");
                    let left = self.pop_value(&location, "Missing lhs");
                    self.stack
                        .push(Value::Bool(left.truthy() && right.truthy()));
                }
                OpCode::Or => {
                    let right = self.pop_value(&location, "Missing rhs");
                    let left = self.pop_value(&location, "Missing lhs");
                    self.stack
                        .push(Value::Bool(left.truthy() || right.truthy()));
                }
                OpCode::Not => {
                    let value = self.pop_value(&location, "Missing operand");
                    self.stack.push(Value::Bool(!value.truthy()));
                }
                OpCode::JmpIfFalse(target) => {
                    let value = self.pop_value(&location, "Missing jump condition");
                    if !value.truthy() {
                        pc = *target;
                        continue;
                    }
                }
                OpCode::JmpIfTrue(target) => {
                    let value = self.pop_value(&location, "Missing jump condition");
                    if value.truthy() {
                        pc = *target;
                        continue;
                    }
                }
                OpCode::JmpIfLocalCmpFalse(left, right, op, target) => {
                    match self.compare_local_operand(&locals, *left, right, *op) {
                        Ok(false) => {
                            pc = *target;
                            continue;
                        }
                        Ok(true) => {}
                        Err(message) => throw!(&message),
                    }
                }
                OpCode::Jmp(target) => {
                    pc = *target;
                    continue;
                }
            }

            pc += 1;
        }
    }

    fn literal_to_value(&self, literal: Literal) -> Value {
        match literal {
            Literal::Null => Value::Null,
            Literal::Bool(value) => Value::Bool(value),
            Literal::Int(value) => Value::Int(value),
            Literal::Float(value) => Value::Float(value),
            Literal::String(value) => Value::String(value),
        }
    }

    fn pop_value(&mut self, location: &SourceLocation, message: &str) -> Value {
        self.stack.pop().unwrap_or_else(|| {
            let _ = self.flush_stdout();
            eprintln!("[Zito VM Error] at {}: {}", location.display(), message);
            std::process::exit(1);
        })
    }

    fn build_runtime_error(
        &self,
        message: &str,
        location: &SourceLocation,
        current_function: &str,
    ) -> String {
        let mut lines = vec![format!("[Error] {message} at {}", location.display())];
        lines.push(format!("  in function {current_function}"));
        for frame in self.frames.iter().rev() {
            if frame.caller_function == "<root>" {
                continue;
            }
            lines.push(format!(
                "  called from {} -> in function {}",
                frame.call_site.display(),
                frame.caller_function
            ));
        }
        lines.join("\n")
    }

    fn resolve_global_alias(&self, name: &str) -> String {
        self.global_aliases
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_string())
    }

    fn lookup_global(&self, name: &str) -> Option<Binding> {
        let resolved = self.resolve_global_alias(name);
        self.globals.get(&resolved).cloned()
    }

    fn resolve_decl_type(&self, value: &Value, ty: &ZType) -> ZType {
        if *ty == ZType::Any && !matches!(value, Value::Null) {
            value.runtime_type()
        } else {
            ty.clone()
        }
    }

    fn default_value_for_type(&self, ty: &ZType) -> Result<Value, String> {
        match ty {
            ZType::Named(name) => {
                if self.struct_templates.contains_key(name) {
                    self.instantiate_empty_struct(name)
                } else if self.enum_templates.contains_key(name) {
                    self.instantiate_default_enum(name)
                } else {
                    Ok(Value::Null)
                }
            }
            _ => Ok(Value::default_for(ty)),
        }
    }

    fn instantiate_empty_struct(&self, name: &str) -> Result<Value, String> {
        let Some(template) = self.struct_templates.get(name) else {
            return Err(format!("Unknown struct '{name}'"));
        };
        let mut fields = HashMap::new();
        for field in &template.fields {
            fields.insert(field.name.clone(), self.default_value_for_type(&field.ty)?);
        }
        Ok(Value::Struct(
            name.to_string(),
            Rc::new(RefCell::new(fields)),
        ))
    }

    fn instantiate_default_enum(&self, name: &str) -> Result<Value, String> {
        let Some(template) = self.enum_templates.get(name) else {
            return Err(format!("Unknown enum '{name}'"));
        };
        let Some(variant) = template.variants.first() else {
            return Err(format!("Enum '{name}' has no variants"));
        };
        self.construct_enum_variant(name, &variant.name, &[])
    }

    fn construct_struct(&self, name: &str, args: &[Value]) -> Result<Value, String> {
        let Some(template) = self.struct_templates.get(name) else {
            return Err(format!("Unknown struct '{name}'"));
        };
        if args.len() > template.fields.len() {
            return Err(format!(
                "Struct '{name}' expects at most {} args, got {}",
                template.fields.len(),
                args.len()
            ));
        }
        let mut fields = HashMap::new();
        for (index, field) in template.fields.iter().enumerate() {
            let value = if let Some(value) = args.get(index) {
                let coerced = self.coerce_if_needed(value.clone(), &field.ty)?;
                if !coerced.matches_type(&field.ty) {
                    return Err(format!(
                        "Type mismatch for field '{}' in struct '{}'",
                        field.name, name
                    ));
                }
                coerced
            } else {
                self.default_value_for_type(&field.ty)?
            };
            fields.insert(field.name.clone(), value);
        }
        Ok(Value::Struct(
            name.to_string(),
            Rc::new(RefCell::new(fields)),
        ))
    }

    fn construct_enum_variant(
        &self,
        enum_name: &str,
        variant_name: &str,
        args: &[Value],
    ) -> Result<Value, String> {
        let Some(template) = self.enum_templates.get(enum_name) else {
            return Err(format!("Unknown enum '{enum_name}'"));
        };
        let Some(variant) = template.variant(variant_name) else {
            return Err(format!(
                "Enum '{enum_name}' has no variant '{variant_name}'"
            ));
        };
        if args.len() != variant.fields.len() {
            return Err(format!(
                "Variant '{}.{}' expected {} args, got {}",
                enum_name,
                variant_name,
                variant.fields.len(),
                args.len()
            ));
        }

        let mut fields = Vec::with_capacity(args.len());
        for (value, ty) in args.iter().cloned().zip(variant.fields.iter()) {
            let coerced = self.coerce_if_needed(value, ty)?;
            if !coerced.matches_type(ty) {
                return Err(format!("Type mismatch in '{}.{}'", enum_name, variant_name));
            }
            fields.push(coerced);
        }
        Ok(Value::Enum(
            enum_name.to_string(),
            variant_name.to_string(),
            Rc::new(fields),
        ))
    }

    fn coerce_if_needed(&self, value: Value, ty: &ZType) -> Result<Value, String> {
        match ty {
            ZType::Any | ZType::Bool | ZType::Void | ZType::Named(_) => Ok(value),
            ZType::Null => Ok(Value::Null),
            ZType::Ptr => match value {
                Value::Null => Ok(Value::Null),
                Value::Ptr(value) => Ok(Value::Ptr(value)),
                Value::Int(value) if value >= 0 => Ok(Value::Ptr(value as usize)),
                other => Ok(other),
            },
            ZType::Int(width) => match value {
                Value::Int(value) => {
                    let (min, max) = width.bounds();
                    if value < min || value > max {
                        Err(format!(
                            "Value {value} does not fit into {}",
                            ZType::Int(width.clone()).display_name()
                        ))
                    } else {
                        Ok(Value::Int(value))
                    }
                }
                other => Ok(other),
            },
            ZType::Float(width) => match value {
                Value::Int(value) => Ok(Value::Float(width.normalize(value as f64))),
                Value::Float(value) => Ok(Value::Float(width.normalize(value))),
                other => Ok(other),
            },
            ZType::String(width) => match value {
                Value::String(value) => {
                    if let Some(max_len) = width.max_len() {
                        if value.len() > max_len {
                            return Err(format!(
                                "String is too long for {}",
                                ZType::String(width.clone()).display_name()
                            ));
                        }
                    }
                    Ok(Value::String(value))
                }
                other => Ok(other),
            },
            ZType::Array(expected) => match value {
                Value::Null => Ok(Value::Null),
                Value::Array(items) => {
                    let items = items.borrow();
                    let mut coerced_items = Vec::with_capacity(items.items.len());
                    for item in &items.items {
                        let coerced = self.coerce_if_needed(item.clone(), expected)?;
                        if !coerced.matches_type(expected) {
                            return Err(format!(
                                "Array element does not match {}",
                                expected.display_name()
                            ));
                        }
                        coerced_items.push(coerced);
                    }
                    Ok(Value::Array(Rc::new(RefCell::new(TypedArray {
                        element_type: expected.as_ref().clone(),
                        items: coerced_items,
                    }))))
                }
                other => Ok(other),
            },
            ZType::Dict(expected_key, expected_value) => match value {
                Value::Null => Ok(Value::Null),
                Value::Dict(items) => {
                    let items = items.borrow();
                    let mut coerced_items = HashMap::with_capacity(items.items.len());
                    for (key, value) in &items.items {
                        let key_value = self.coerce_if_needed(key.to_value(), expected_key)?;
                        if !key_value.matches_type(expected_key) {
                            return Err(format!(
                                "Dict key does not match {}",
                                expected_key.display_name()
                            ));
                        }
                        let Some(dict_key) = DictKey::from_value(&key_value) else {
                            return Err("Unsupported dictionary key type".to_string());
                        };
                        let coerced_value = self.coerce_if_needed(value.clone(), expected_value)?;
                        if !coerced_value.matches_type(expected_value) {
                            return Err(format!(
                                "Dict value does not match {}",
                                expected_value.display_name()
                            ));
                        }
                        coerced_items.insert(dict_key, coerced_value);
                    }
                    Ok(Value::Dict(Rc::new(RefCell::new(TypedDict {
                        key_type: expected_key.as_ref().clone(),
                        value_type: expected_value.as_ref().clone(),
                        items: coerced_items,
                    }))))
                }
                other => Ok(other),
            },
        }
    }

    fn call_method(
        &mut self,
        object: Value,
        name: &str,
        args: &[Value],
        location: &SourceLocation,
    ) -> Result<CallDispatch, String> {
        let value = match (object, name) {
            (Value::String(value), "toupper") => {
                CallDispatch::Return(Value::String(value.to_uppercase()))
            }
            (Value::String(value), "tolower") => {
                CallDispatch::Return(Value::String(value.to_lowercase()))
            }
            (Value::String(value), "length") => {
                CallDispatch::Return(Value::Int(value.chars().count() as i64))
            }
            (Value::String(value), "contains") => match args.first() {
                Some(Value::String(substring)) => {
                    CallDispatch::Return(Value::Bool(value.contains(substring)))
                }
                _ => CallDispatch::Return(Value::Bool(false)),
            },
            (Value::String(value), "trim") => {
                CallDispatch::Return(Value::String(value.trim().to_string()))
            }
            (Value::String(value), "startswith") => match args.first() {
                Some(Value::String(prefix)) => {
                    CallDispatch::Return(Value::Bool(value.starts_with(prefix)))
                }
                _ => return Err("startswith(prefix) expects a string".to_string()),
            },
            (Value::String(value), "endswith") => match args.first() {
                Some(Value::String(suffix)) => {
                    CallDispatch::Return(Value::Bool(value.ends_with(suffix)))
                }
                _ => return Err("endswith(suffix) expects a string".to_string()),
            },
            (Value::String(value), "replace") => match (args.first(), args.get(1)) {
                (Some(Value::String(from)), Some(Value::String(to))) => {
                    CallDispatch::Return(Value::String(value.replace(from, to)))
                }
                _ => return Err("replace(old, new) expects two strings".to_string()),
            },
            (Value::String(value), "split") => match args.first() {
                Some(Value::String(separator)) => {
                    let items = if separator.is_empty() {
                        value
                            .chars()
                            .map(|item| Value::String(item.to_string()))
                            .collect::<Vec<_>>()
                    } else {
                        value
                            .split(separator)
                            .map(|item| Value::String(item.to_string()))
                            .collect::<Vec<_>>()
                    };
                    CallDispatch::Return(Value::Array(Rc::new(RefCell::new(TypedArray {
                        element_type: ZType::string(),
                        items,
                    }))))
                }
                _ => return Err("split(separator) expects a string separator".to_string()),
            },
            (Value::Array(items), "addlast") => {
                let mut items = items.borrow_mut();
                let value = self.coerce_if_needed(
                    args.first().cloned().unwrap_or(Value::Null),
                    &items.element_type,
                )?;
                if !value.matches_type(&items.element_type) {
                    return Err("Array element type mismatch".to_string());
                }
                items.items.push(value);
                CallDispatch::Return(Value::Null)
            }
            (Value::Array(items), "addfirst") => {
                let mut items = items.borrow_mut();
                let value = self.coerce_if_needed(
                    args.first().cloned().unwrap_or(Value::Null),
                    &items.element_type,
                )?;
                if !value.matches_type(&items.element_type) {
                    return Err("Array element type mismatch".to_string());
                }
                items.items.insert(0, value);
                CallDispatch::Return(Value::Null)
            }
            (Value::Array(items), "mlength") => {
                CallDispatch::Return(Value::Int(items.borrow().items.len() as i64))
            }
            (Value::Array(items), "length") => {
                CallDispatch::Return(Value::Int(items.borrow().items.len() as i64))
            }
            (Value::Array(items), "first") => {
                CallDispatch::Return(items.borrow().items.first().cloned().unwrap_or(Value::Null))
            }
            (Value::Array(items), "last") => {
                CallDispatch::Return(items.borrow().items.last().cloned().unwrap_or(Value::Null))
            }
            (Value::Array(items), "clear") => {
                items.borrow_mut().items.clear();
                CallDispatch::Return(Value::Null)
            }
            (Value::Array(items), "remove") => {
                let Some(Value::Int(index)) = args.first() else {
                    return Err("remove(index) expects an int".to_string());
                };
                let mut items = items.borrow_mut();
                if *index <= 0 || *index as usize > items.items.len() {
                    return Err("Array remove index out of bounds".to_string());
                }
                items.items.remove((*index - 1) as usize);
                CallDispatch::Return(Value::Null)
            }
            (Value::Array(items), "contains") => CallDispatch::Return(Value::Bool(
                items
                    .borrow()
                    .items
                    .contains(args.first().unwrap_or(&Value::Null)),
            )),
            (Value::Dict(items), "length") => {
                CallDispatch::Return(Value::Int(items.borrow().items.len() as i64))
            }
            (Value::Dict(items), "keys") => {
                let borrowed = items.borrow();
                let values = borrowed
                    .items
                    .keys()
                    .map(DictKey::to_value)
                    .collect::<Vec<_>>();
                CallDispatch::Return(Value::Array(Rc::new(RefCell::new(TypedArray {
                    element_type: borrowed.key_type.clone(),
                    items: values,
                }))))
            }
            (Value::Dict(items), "values") => {
                let borrowed = items.borrow();
                let values = borrowed.items.values().cloned().collect::<Vec<_>>();
                CallDispatch::Return(Value::Array(Rc::new(RefCell::new(TypedArray {
                    element_type: borrowed.value_type.clone(),
                    items: values,
                }))))
            }
            (Value::Dict(items), "remove") => {
                if let Some(key) = args.first().and_then(DictKey::from_value) {
                    items.borrow_mut().items.remove(&key);
                }
                CallDispatch::Return(Value::Null)
            }
            (Value::Dict(items), "contains") => match args.first() {
                Some(value) => {
                    let Some(key) = DictKey::from_value(value) else {
                        return Ok(CallDispatch::Return(Value::Bool(false)));
                    };
                    CallDispatch::Return(Value::Bool(items.borrow().items.contains_key(&key)))
                }
                _ => CallDispatch::Return(Value::Bool(false)),
            },
            (Value::Float(value), "raw") => CallDispatch::Return(Value::String(value.to_string())),
            (Value::Unit(unit), member) => {
                let key = format!("{unit}::{member}");
                let Some(binding) = self.lookup_global(&key) else {
                    return Err(format!("Unit '{unit}' has no member '{member}'"));
                };
                return self.invoke_callable(binding.value, args, location);
            }
            (Value::EnumType(enum_name), variant) => {
                CallDispatch::Return(self.construct_enum_variant(&enum_name, variant, args)?)
            }
            (value, "__call") => return self.invoke_callable(value, args, location),
            _ => return Err(format!("Method '{name}' not found for given type")),
        };
        Ok(value)
    }

    fn invoke_callable(
        &mut self,
        function_value: Value,
        args: &[Value],
        _location: &SourceLocation,
    ) -> Result<CallDispatch, String> {
        match function_value {
            Value::Func(name) => {
                let Some(function) = self.funcs.get(&name).cloned() else {
                    return Err(format!("Function '{name}' not found"));
                };
                if function.arity != args.len() {
                    return Err(format!(
                        "Function '{name}' expected {} args, got {}",
                        function.arity,
                        args.len()
                    ));
                }
                Ok(CallDispatch::EnterFunction(name, function))
            }
            Value::ExternFunc(handle) => self.call_extern(&handle, args).map(CallDispatch::Return),
            Value::StructType(name) => self.construct_struct(&name, args).map(CallDispatch::Return),
            Value::EnumVariantCtor(enum_name, variant) => self
                .construct_enum_variant(&enum_name, &variant, args)
                .map(CallDispatch::Return),
            _ => Err("Value is not callable".to_string()),
        }
    }

    fn infer_array_element_type(&self, items: &[Value]) -> ZType {
        let mut ty = ZType::Any;
        for item in items {
            let item_ty = item.runtime_type();
            if ty == ZType::Any {
                ty = item_ty;
            } else if ty != item_ty {
                return ZType::Any;
            }
        }
        ty
    }

    fn infer_dict_key_type(&self, keys: &[Value]) -> ZType {
        self.infer_array_element_type(keys)
    }

    fn infer_dict_value_type(&self, values: &[Value]) -> ZType {
        self.infer_array_element_type(values)
    }

    fn load_element(&mut self, _location: &SourceLocation) -> Result<Value, String> {
        let index = self
            .stack
            .pop()
            .ok_or_else(|| "Missing index".to_string())?;
        let object = self
            .stack
            .pop()
            .ok_or_else(|| "Missing indexed value".to_string())?;
        match (object, index) {
            (Value::Array(items), Value::Int(index)) => {
                let items = items.borrow();
                if index <= 0 || index as usize > items.items.len() {
                    Err("Index out of bounds".to_string())
                } else {
                    Ok(items.items[(index - 1) as usize].clone())
                }
            }
            (Value::Dict(items), key) => {
                let Some(key) = DictKey::from_value(&key) else {
                    return Err("Unsupported dictionary key type".to_string());
                };
                Ok(items
                    .borrow()
                    .items
                    .get(&key)
                    .cloned()
                    .unwrap_or(Value::Null))
            }
            _ => Err("Unsupported indexed access".to_string()),
        }
    }

    fn store_element(&mut self, _location: &SourceLocation) -> Result<(), String> {
        let value = self
            .stack
            .pop()
            .ok_or_else(|| "Missing value to store".to_string())?;
        let index = self
            .stack
            .pop()
            .ok_or_else(|| "Missing index".to_string())?;
        let object = self
            .stack
            .pop()
            .ok_or_else(|| "Missing indexed target".to_string())?;
        match (object, index) {
            (Value::Array(items), Value::Int(index)) => {
                let mut items = items.borrow_mut();
                if index <= 0 || index as usize > items.items.len() {
                    Err("Index out of bounds".to_string())
                } else {
                    let value = self.coerce_if_needed(value, &items.element_type)?;
                    if !value.matches_type(&items.element_type) {
                        return Err("Array element type mismatch".to_string());
                    }
                    items.items[(index - 1) as usize] = value;
                    Ok(())
                }
            }
            (Value::Dict(items), key) => {
                let mut items = items.borrow_mut();
                let key_value = self.coerce_if_needed(key, &items.key_type)?;
                if !key_value.matches_type(&items.key_type) {
                    return Err("Dictionary key type mismatch".to_string());
                }
                let Some(dict_key) = DictKey::from_value(&key_value) else {
                    return Err("Unsupported dictionary key type".to_string());
                };
                let value = self.coerce_if_needed(value, &items.value_type)?;
                if !value.matches_type(&items.value_type) {
                    return Err("Dictionary value type mismatch".to_string());
                }
                items.items.insert(dict_key, value);
                Ok(())
            }
            _ => Err("Unsupported indexed assignment".to_string()),
        }
    }

    fn call_builtin(
        &mut self,
        name: &str,
        args: &[Value],
        location: &SourceLocation,
    ) -> Result<Value, String> {
        match name {
            "cout" => {
                self.print_values(args, None, false)?;
                Ok(Value::Null)
            }
            "dbg" => {
                self.print_values(args, Some(location.display()), true)?;
                Ok(Value::Null)
            }
            "flush" => {
                self.flush_stdout()?;
                Ok(Value::Null)
            }
            "intin" | "stringin" | "floatin" => {
                let max = match args.first() {
                    Some(Value::Int(value)) => *value as usize,
                    _ => 0,
                };
                let filter = match name {
                    "intin" => FilterType::Int,
                    "stringin" => FilterType::String,
                    _ => FilterType::Float,
                };
                Ok(Value::Filter(filter, max))
            }
            "cin" => self.read_input(args),
            "sin" => Ok(Value::Float(self.expect_number(args.first())?.sin())),
            "cos" => Ok(Value::Float(self.expect_number(args.first())?.cos())),
            "int" => Ok(Value::Int(self.expect_number(args.first())? as i64)),
            "float" => Ok(Value::Float(self.expect_number(args.first())?)),
            "wait" => {
                self.flush_stdout()?;
                let seconds = self.expect_number(args.first())?;
                thread::sleep(Duration::from_secs_f64(seconds));
                Ok(Value::Null)
            }
            "exit" | "quit" => {
                let _ = self.flush_stdout();
                std::process::exit(0)
            }
            "__abs" => self.builtin_abs(args),
            "__round" => Ok(Value::Int(self.expect_number(args.first())?.round() as i64)),
            "__floor" => Ok(Value::Int(self.expect_number(args.first())?.floor() as i64)),
            "__ceil" => Ok(Value::Int(self.expect_number(args.first())?.ceil() as i64)),
            "__sqrt" => Ok(Value::Float(self.expect_number(args.first())?.sqrt())),
            "__pow" => Ok(Value::Float(
                self.expect_number(args.first())?
                    .powf(self.expect_number(args.get(1))?),
            )),
            "__min" => self.builtin_min(args),
            "__max" => self.builtin_max(args),
            "__clamp" => self.builtin_clamp(args),
            "__random" => self.builtin_random(args),
            "__seed_random" => self.builtin_seed_random(args),
            "__float_bits" => Ok(Value::Int(
                self.expect_number(args.first())?.to_bits() as i64
            )),
            "__bits_float" => match args.first() {
                Some(Value::Int(bits)) => Ok(Value::Float(f64::from_bits(*bits as u64))),
                _ => Err("__bits_float(bits) expects a longint".to_string()),
            },
            "__get_env" => self.builtin_get_env(args),
            "__get_os" => Ok(Value::String(self.os_name.clone())),
            "__set_os" => self.builtin_set_os(args),
            "__get_time" => {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_err(|err| err.to_string())?;
                Ok(Value::Float(now.as_secs_f64()))
            }
            "__raylib_draw_visible_tiles" => self.builtin_raylib_draw_visible_tiles(args),
            "__file_read" => self.builtin_file_read(args),
            "__file_write" => self.builtin_file_write(args),
            "__file_append" => self.builtin_file_append(args),
            "__file_exists" => self.builtin_file_exists(args),
            "__file_delete" => self.builtin_file_delete(args),
            "__cls" => self.builtin_cls(),
            _ => Ok(Value::Null),
        }
    }

    fn print_values(
        &mut self,
        args: &[Value],
        prefix: Option<String>,
        flush_after: bool,
    ) -> Result<(), String> {
        let mut output = String::with_capacity(prefix.as_ref().map_or(32, |p| p.len() + 16));
        if let Some(prefix) = prefix {
            output.push_str("[dbg ");
            output.push_str(&prefix);
            output.push_str("] ");
        }
        let mut needs_space = false;
        for arg in args {
            if matches!(arg, Value::String(value) if value == "\n") {
                output.push('\n');
                needs_space = false;
            } else {
                if needs_space {
                    output.push(' ');
                }
                self.append_print_value(&mut output, arg);
                needs_space = true;
            }
        }
        output.push('\n');
        self.stdout_buffer.extend_from_slice(output.as_bytes());
        if flush_after || self.stdout_buffer.len() >= 64 * 1024 {
            self.flush_stdout()?;
        }
        Ok(())
    }

    fn append_print_value(&self, output: &mut String, value: &Value) {
        match value {
            Value::Null => output.push_str("null"),
            Value::Bool(value) => output.push_str(if *value { "true" } else { "false" }),
            Value::Ptr(value) => {
                let _ = write!(output, "0x{value:X}");
            }
            Value::Int(value) => {
                let _ = write!(output, "{value}");
            }
            Value::String(value) => output.push_str(value),
            _ => output.push_str(&value.to_string(false)),
        }
    }

    fn flush_stdout(&mut self) -> Result<(), String> {
        if self.stdout_buffer.is_empty() {
            return Ok(());
        }
        let mut stdout = io::stdout().lock();
        stdout
            .write_all(&self.stdout_buffer)
            .map_err(|err| err.to_string())?;
        stdout.flush().map_err(|err| err.to_string())?;
        self.stdout_buffer.clear();
        Ok(())
    }

    fn read_input(&mut self, args: &[Value]) -> Result<Value, String> {
        self.flush_stdout()?;
        let filter = args.first().cloned();
        let mut input = String::new();
        io::stdin()
            .read_line(&mut input)
            .map_err(|err| err.to_string())?;
        let mut input = input.trim().to_string();
        match filter {
            Some(Value::Filter(FilterType::Int, limit)) => {
                input.retain(|ch| ch.is_ascii_digit());
                if limit > 0 {
                    input.truncate(limit);
                }
                if input.is_empty() {
                    input.push('0');
                }
                Ok(Value::Int(input.parse().unwrap_or(0)))
            }
            Some(Value::Filter(FilterType::Float, limit)) => {
                let mut has_dot = false;
                input.retain(|ch| {
                    if ch == '.' && !has_dot {
                        has_dot = true;
                        return true;
                    }
                    ch.is_ascii_digit()
                });
                if limit > 0 {
                    input.truncate(limit);
                }
                if input.is_empty() {
                    input = "0.0".to_string();
                }
                Ok(Value::Float(input.parse().unwrap_or(0.0)))
            }
            Some(Value::Filter(FilterType::String, limit)) => {
                input.retain(|ch| !ch.is_ascii_digit());
                if limit > 0 {
                    input.truncate(limit);
                }
                Ok(Value::String(input))
            }
            _ => Ok(Value::String(input)),
        }
    }

    fn expect_number(&self, value: Option<&Value>) -> Result<f64, String> {
        match value {
            Some(Value::Int(value)) => Ok(*value as f64),
            Some(Value::Float(value)) => Ok(*value),
            Some(Value::String(value)) => value
                .parse::<f64>()
                .map_err(|_| "Expected numeric string".to_string()),
            _ => Err("Expected numeric argument".to_string()),
        }
    }

    fn builtin_abs(&self, args: &[Value]) -> Result<Value, String> {
        match args.first() {
            Some(Value::Int(value)) => Ok(Value::Int(value.abs())),
            Some(Value::Float(value)) => Ok(Value::Float(value.abs())),
            _ => Err("abs(value) expects an int or float".to_string()),
        }
    }

    fn builtin_min(&self, args: &[Value]) -> Result<Value, String> {
        match (args.first(), args.get(1)) {
            (Some(Value::Int(a)), Some(Value::Int(b))) => Ok(Value::Int((*a).min(*b))),
            _ => Ok(Value::Float(
                self.expect_number(args.first())?
                    .min(self.expect_number(args.get(1))?),
            )),
        }
    }

    fn builtin_max(&self, args: &[Value]) -> Result<Value, String> {
        match (args.first(), args.get(1)) {
            (Some(Value::Int(a)), Some(Value::Int(b))) => Ok(Value::Int((*a).max(*b))),
            _ => Ok(Value::Float(
                self.expect_number(args.first())?
                    .max(self.expect_number(args.get(1))?),
            )),
        }
    }

    fn builtin_clamp(&self, args: &[Value]) -> Result<Value, String> {
        let value = self.expect_number(args.first())?;
        let min = self.expect_number(args.get(1))?;
        let max = self.expect_number(args.get(2))?;
        if max < min {
            return Err("clamp(value, min, max) expects max >= min".to_string());
        }
        let clamped = value.max(min).min(max);
        if matches!(args.first(), Some(Value::Int(_)))
            && matches!(args.get(1), Some(Value::Int(_)))
            && matches!(args.get(2), Some(Value::Int(_)))
        {
            Ok(Value::Int(clamped as i64))
        } else {
            Ok(Value::Float(clamped))
        }
    }

    fn builtin_random(&mut self, args: &[Value]) -> Result<Value, String> {
        let min = self.expect_number(args.first())? as i64;
        let max = self.expect_number(args.get(1))? as i64;
        self.next_random_value(min, max).map(Value::Int)
    }

    fn builtin_seed_random(&mut self, args: &[Value]) -> Result<Value, String> {
        let seed = self.expect_int_arg(args.first(), "seed")?;
        self.random_seed = seed as u64;
        Ok(Value::Null)
    }

    fn builtin_get_env(&self, args: &[Value]) -> Result<Value, String> {
        let Some(Value::String(name)) = args.first() else {
            return Err("get_env(name) expects a string".to_string());
        };
        Ok(Value::String(env::var(name).unwrap_or_default()))
    }

    fn builtin_set_os(&mut self, args: &[Value]) -> Result<Value, String> {
        let Some(Value::String(name)) = args.first() else {
            return Err("set_os(name) expects a string".to_string());
        };
        self.os_name = name.clone();
        Ok(Value::Bool(true))
    }

    fn builtin_file_read(&self, args: &[Value]) -> Result<Value, String> {
        let Some(Value::String(path)) = args.first() else {
            return Err("file_read(path) expects a string path".to_string());
        };
        let content = fs::read_to_string(path).map_err(|err| err.to_string())?;
        Ok(Value::String(content))
    }

    fn builtin_file_write(&self, args: &[Value]) -> Result<Value, String> {
        let Some(Value::String(path)) = args.first() else {
            return Err("file_write(path, format, content) expects a path".to_string());
        };
        let format = match args.get(1) {
            Some(Value::String(value)) => value.clone(),
            _ => String::new(),
        };
        let content = match args.get(2) {
            Some(Value::String(value)) => value.clone(),
            Some(value) => value.to_string(false),
            None => String::new(),
        };
        let final_path = self.resolve_output_path(path, &format);
        fs::write(&final_path, content).map_err(|err| err.to_string())?;
        Ok(Value::Bool(true))
    }

    fn builtin_file_append(&self, args: &[Value]) -> Result<Value, String> {
        let Some(Value::String(path)) = args.first() else {
            return Err("file_append(path, content) expects a path".to_string());
        };
        let content = match args.get(1) {
            Some(Value::String(value)) => value.clone(),
            Some(value) => value.to_string(false),
            None => String::new(),
        };
        let mut options = fs::OpenOptions::new();
        options.create(true).append(true);
        let mut file = options.open(path).map_err(|err| err.to_string())?;
        file.write_all(content.as_bytes())
            .map_err(|err| err.to_string())?;
        Ok(Value::Bool(true))
    }

    fn builtin_file_exists(&self, args: &[Value]) -> Result<Value, String> {
        let Some(Value::String(path)) = args.first() else {
            return Err("file_exists(path) expects a string path".to_string());
        };
        Ok(Value::Bool(Path::new(path).exists()))
    }

    fn builtin_file_delete(&self, args: &[Value]) -> Result<Value, String> {
        let Some(Value::String(path)) = args.first() else {
            return Err("file_delete(path) expects a string path".to_string());
        };
        let path = Path::new(path);
        if !path.exists() {
            return Ok(Value::Bool(false));
        }
        fs::remove_file(path).map_err(|err| err.to_string())?;
        Ok(Value::Bool(true))
    }

    fn builtin_cls(&mut self) -> Result<Value, String> {
        self.flush_stdout()?;
        if cfg!(windows) {
            let _ = Command::new("cmd").args(["/C", "cls"]).status();
        } else {
            let _ = Command::new("clear").status();
        }
        print!("\x1B[2J\x1B[1;1H");
        io::stdout().flush().map_err(|err| err.to_string())?;
        Ok(Value::Null)
    }

    fn builtin_raylib_draw_visible_tiles(&mut self, args: &[Value]) -> Result<Value, String> {
        if args.len() != 16 {
            return Err("__raylib_draw_visible_tiles(...) expects 16 args".to_string());
        }

        let draw_texture_region_i = self.resolve_raylib_draw_texture_region_i()?;
        let tiles = self.expect_array_arg(args.get(0), "tiles")?;
        let tile_visuals = self.expect_array_arg(args.get(1), "tile_visuals")?;
        let surface_y = self.expect_array_arg(args.get(2), "surface_y")?;
        let map_w = self.expect_int_arg(args.get(3), "map_w")? as usize;
        let start_x = self.expect_int_arg(args.get(4), "start_x")?;
        let end_x = self.expect_int_arg(args.get(5), "end_x")?;
        let start_y = self.expect_int_arg(args.get(6), "start_y")?;
        let end_y = self.expect_int_arg(args.get(7), "end_y")?;
        let tile_size = self.expect_int_arg(args.get(8), "tile_size")? as i32;
        let player_center_x = self.expect_number(args.get(9))? as f32;
        let player_center_y = self.expect_number(args.get(10))? as f32;
        let world_tint = self.expect_int_arg(args.get(11), "world_tint")? as i32;
        let dirt_handle = self.expect_ptr_arg(args.get(12), "dirt_handle")?;
        let sand_handle = self.expect_ptr_arg(args.get(13), "sand_handle")?;
        let stone_handle = self.expect_ptr_arg(args.get(14), "stone_handle")?;
        let wood_handle = self.expect_ptr_arg(args.get(15), "wood_handle")?;

        if map_w == 0 || tile_size <= 0 {
            return Ok(Value::Null);
        }

        let tiles = tiles.borrow();
        let surface_y = surface_y.borrow();
        let mut tile_visuals = tile_visuals.borrow_mut();

        if tiles.items.is_empty() || tile_visuals.items.len() < tiles.items.len() {
            return Ok(Value::Null);
        }

        let map_h = tiles.items.len() / map_w;
        if map_h == 0 {
            return Ok(Value::Null);
        }

        let start_x = start_x.clamp(0, map_w.saturating_sub(1) as i64) as usize;
        let end_x = end_x.clamp(0, map_w.saturating_sub(1) as i64) as usize;
        let start_y = start_y.clamp(0, map_h.saturating_sub(1) as i64) as usize;
        let end_y = end_y.clamp(0, map_h.saturating_sub(1) as i64) as usize;
        if start_x > end_x || start_y > end_y {
            return Ok(Value::Null);
        }

        let tile_size_f = tile_size as f32;
        let half_tile = tile_size_f * 0.5;
        let glow_radius = tile_size_f * 7.0;
        let glow_radius_sq = glow_radius * glow_radius;
        let (world_r, world_g, world_b, _) = Self::unpack_rgba(world_tint);

        for y in start_y..=end_y {
            let row_index = y * map_w;
            for x in start_x..=end_x {
                let index = row_index + x;
                let block = Self::value_as_i64(&tiles.items[index]).unwrap_or(0);
                if block == 0 {
                    continue;
                }

                let mut sprite_index = Self::value_as_i64(&tile_visuals.items[index]).unwrap_or(-1);
                if sprite_index < 0 {
                    sprite_index =
                        Self::find_fast_tile_sprite(&tiles.items, map_w, map_h, x, y, block);
                    tile_visuals.items[index] = Value::Int(sprite_index);
                }
                let (src_x, src_y) = Self::fast_tile_sprite_coords(sprite_index);

                let mut light = 1.0f32;
                let surface = surface_y
                    .items
                    .get(x)
                    .and_then(Self::value_as_i64)
                    .unwrap_or(0) as i32;
                if y as i32 > surface {
                    light = 1.0 - ((y as i32 - surface) as f32 * 0.08);
                    if light < 0.12 {
                        light = 0.12;
                    }
                }

                let px = x as f32 * tile_size_f + half_tile;
                let py = y as f32 * tile_size_f + half_tile;
                let dx = px - player_center_x;
                let dy = py - player_center_y;
                let dist_sq = (dx * dx) + (dy * dy);
                if dist_sq < glow_radius_sq {
                    let glow = 0.65 - (dist_sq.sqrt() / glow_radius);
                    if glow > light {
                        light = glow;
                    }
                }

                let tint = Self::pack_rgba(
                    ((world_r as f32) * light).clamp(0.0, 255.0) as u8,
                    ((world_g as f32) * light).clamp(0.0, 255.0) as u8,
                    ((world_b as f32) * light).clamp(0.0, 255.0) as u8,
                    255,
                );
                let texture_handle = match block {
                    2 => sand_handle,
                    3 => stone_handle,
                    4 => wood_handle,
                    _ => dirt_handle,
                };

                unsafe {
                    draw_texture_region_i(
                        texture_handle,
                        src_x,
                        src_y,
                        16,
                        16,
                        x as i32 * tile_size,
                        y as i32 * tile_size,
                        tile_size,
                        tile_size,
                        tint,
                    );
                }
            }
        }

        Ok(Value::Null)
    }

    fn resolve_output_path(&self, path: &str, format: &str) -> String {
        let mut path_buf = std::path::PathBuf::from(path);
        if !format.is_empty() && path_buf.extension().is_none() {
            path_buf.set_extension(format.trim_start_matches('.'));
        }
        path_buf.to_string_lossy().to_string()
    }

    fn expect_array_arg(
        &self,
        value: Option<&Value>,
        name: &str,
    ) -> Result<Rc<RefCell<TypedArray>>, String> {
        match value {
            Some(Value::Array(items)) => Ok(Rc::clone(items)),
            _ => Err(format!("{name} must be an array")),
        }
    }

    fn expect_int_arg(&self, value: Option<&Value>, name: &str) -> Result<i64, String> {
        match value {
            Some(Value::Int(value)) => Ok(*value),
            Some(other) => Ok(self.expect_number(Some(other))? as i64),
            None => Err(format!("{name} must be numeric")),
        }
    }

    fn expect_ptr_arg(&self, value: Option<&Value>, name: &str) -> Result<usize, String> {
        match value {
            Some(Value::Ptr(value)) => Ok(*value),
            Some(Value::Null) => Ok(0),
            _ => Err(format!("{name} must be a pointer")),
        }
    }

    fn resolve_raylib_draw_texture_region_i(&mut self) -> Result<FastDrawTextureRegionIFn, String> {
        if let Some(func) = self.raylib_draw_texture_region_i {
            return Ok(func);
        }

        self.ensure_ffi_library(RAYLIB_BRIDGE_LIB)?;
        let library = self
            .ffi_libs
            .get(RAYLIB_BRIDGE_LIB)
            .cloned()
            .ok_or_else(|| "Failed to load raylib bridge library".to_string())?;
        let symbol = unsafe {
            library
                .get::<FastDrawTextureRegionIFn>(b"zt_draw_texture_region_i\0")
                .map_err(|err| err.to_string())?
        };
        let func = *symbol;
        self.raylib_draw_texture_region_i = Some(func);
        Ok(func)
    }

    fn value_as_i64(value: &Value) -> Option<i64> {
        match value {
            Value::Int(value) => Some(*value),
            Value::Bool(value) => Some(i64::from(*value)),
            _ => None,
        }
    }

    fn unpack_rgba(color: i32) -> (u8, u8, u8, u8) {
        let raw = color as u32;
        (
            (raw & 0xFF) as u8,
            ((raw >> 8) & 0xFF) as u8,
            ((raw >> 16) & 0xFF) as u8,
            ((raw >> 24) & 0xFF) as u8,
        )
    }

    fn pack_rgba(r: u8, g: u8, b: u8, a: u8) -> i32 {
        (u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16) | (u32::from(a) << 24)) as i32
    }

    fn fast_tile_sprite_coords(sprite_index: i64) -> (i32, i32) {
        TILE_SPRITE_COORDS_FAST
            .get(sprite_index as usize)
            .copied()
            .unwrap_or((16, 16))
    }

    fn same_fast_block(
        tiles: &[Value],
        map_w: usize,
        map_h: usize,
        x: isize,
        y: isize,
        block: i64,
    ) -> bool {
        if x < 0 || y < 0 || x as usize >= map_w || y as usize >= map_h {
            return false;
        }
        let index = y as usize * map_w + x as usize;
        Self::value_as_i64(&tiles[index]).unwrap_or(0) == block
    }

    fn find_fast_tile_sprite(
        tiles: &[Value],
        map_w: usize,
        map_h: usize,
        x: usize,
        y: usize,
        block: i64,
    ) -> i64 {
        let x = x as isize;
        let y = y as isize;
        let mut mask = 0usize;
        if Self::same_fast_block(tiles, map_w, map_h, x - 1, y - 1, block) {
            mask |= 1;
        }
        if Self::same_fast_block(tiles, map_w, map_h, x, y - 1, block) {
            mask |= 2;
        }
        if Self::same_fast_block(tiles, map_w, map_h, x + 1, y - 1, block) {
            mask |= 4;
        }
        if Self::same_fast_block(tiles, map_w, map_h, x - 1, y, block) {
            mask |= 8;
        }
        if Self::same_fast_block(tiles, map_w, map_h, x + 1, y, block) {
            mask |= 16;
        }
        if Self::same_fast_block(tiles, map_w, map_h, x - 1, y + 1, block) {
            mask |= 32;
        }
        if Self::same_fast_block(tiles, map_w, map_h, x, y + 1, block) {
            mask |= 64;
        }
        if Self::same_fast_block(tiles, map_w, map_h, x + 1, y + 1, block) {
            mask |= 128;
        }
        TILE_MASK_TO_SPRITE_FAST.get(mask).copied().unwrap_or(5) as i64
    }

    fn ensure_ffi_library(&mut self, lib: &str) -> Result<(), String> {
        if !self.ffi_libs.contains_key(lib) {
            let path = self.resolve_library_path(lib);
            let library = unsafe { Library::new(&path) }.map_err(|err| err.to_string())?;
            self.ffi_libs.insert(lib.to_string(), Rc::new(library));
        }
        Ok(())
    }

    fn resolve_library_path(&self, lib: &str) -> PathBuf {
        let raw = Path::new(lib);
        let file_name = raw.file_name();

        if let (Some(dir), Some(name)) = (&self.embedded_lib_dir, file_name) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return candidate;
            }
        }

        if raw.is_absolute() || raw.is_file() {
            return raw.to_path_buf();
        }

        if let Some(app_dir) = &self.app_dir {
            let direct = app_dir.join(raw);
            if direct.is_file() {
                return direct;
            }
            if let Some(name) = file_name {
                let sibling = app_dir.join(name);
                if sibling.is_file() {
                    return sibling;
                }
                let lib_child = app_dir.join("lib").join(name);
                if lib_child.is_file() {
                    return lib_child;
                }
            }
        }

        raw.to_path_buf()
    }

    fn apply_local_binary_assign(
        &self,
        locals: &mut [Binding],
        index: usize,
        rhs: Value,
        op: &str,
    ) -> Result<(), String> {
        let binding = locals
            .get_mut(index)
            .ok_or_else(|| format!("Local slot {index} not found"))?;
        if !binding.mutable {
            return Err(format!("Cannot assign to const local slot {index}"));
        }
        if let Some(result) = Self::fast_numeric_binary(&binding.value, &rhs, op) {
            let result = result?;
            return self.store_binding_value(
                binding,
                result,
                &format!("Type mismatch on local store for slot {index}"),
            );
        }
        let result = self.apply_binary_values(binding.value.clone(), rhs, op)?;
        self.store_binding_value(
            binding,
            result,
            &format!("Type mismatch on local store for slot {index}"),
        )
    }

    fn adjust_local(
        &self,
        locals: &mut [Binding],
        index: usize,
        delta: i64,
    ) -> Result<Value, String> {
        let binding = locals
            .get_mut(index)
            .ok_or_else(|| format!("Local slot {index} not found"))?;
        if !binding.mutable {
            return Err(format!("Cannot assign to const local slot {index}"));
        }
        let old = binding.value.clone();
        let updated = match &old {
            Value::Int(value) => Value::Int(if delta >= 0 {
                value.wrapping_add(delta)
            } else {
                value.wrapping_sub(-delta)
            }),
            Value::Float(value) => Value::Float(value + delta as f64),
            _ => self.apply_binary_values(
                old.clone(),
                Value::Int(delta.abs()),
                if delta >= 0 { "add" } else { "sub" },
            )?,
        };
        self.store_binding_value(
            binding,
            updated,
            &format!("Type mismatch on local store for slot {index}"),
        )?;
        Ok(old)
    }

    fn step_local(&self, locals: &mut [Binding], index: usize, delta: i64) -> Result<(), String> {
        let binding = locals
            .get_mut(index)
            .ok_or_else(|| format!("Local slot {index} not found"))?;
        if !binding.mutable {
            return Err(format!("Cannot assign to const local slot {index}"));
        }
        let updated = match &binding.value {
            Value::Int(value) => Value::Int(if delta >= 0 {
                value.wrapping_add(delta)
            } else {
                value.wrapping_sub(-delta)
            }),
            Value::Float(value) => Value::Float(value + delta as f64),
            _ => self.apply_binary_values(
                binding.value.clone(),
                Value::Int(delta.abs()),
                if delta >= 0 { "add" } else { "sub" },
            )?,
        };
        self.store_binding_value(
            binding,
            updated,
            &format!("Type mismatch on local store for slot {index}"),
        )
    }

    fn apply_local_scaled_add(
        &self,
        locals: &mut [Binding],
        target_index: usize,
        source_index: usize,
        mul: i64,
        div: i64,
    ) -> Result<(), String> {
        if div == 0 {
            return Err("Division by zero".to_string());
        }
        enum ScaledSource {
            Int(i64),
            Float(f64),
            Other(Value),
        }

        let source = match locals.get(source_index) {
            Some(binding) => match &binding.value {
                Value::Int(value) => ScaledSource::Int(*value),
                Value::Float(value) => ScaledSource::Float(*value),
                other => ScaledSource::Other(other.clone()),
            },
            None => return Err(format!("Local slot {source_index} not found")),
        };

        let binding = locals
            .get_mut(target_index)
            .ok_or_else(|| format!("Local slot {target_index} not found"))?;
        if !binding.mutable {
            return Err(format!("Cannot assign to const local slot {target_index}"));
        }

        match (&binding.value, &source) {
            (Value::Int(target), ScaledSource::Int(source)) => {
                let updated = Value::Int(target.wrapping_add(source.wrapping_mul(mul) / div));
                return self.store_binding_value(
                    binding,
                    updated,
                    &format!("Type mismatch on local store for slot {target_index}"),
                );
            }
            (Value::Float(target), ScaledSource::Int(source)) => {
                let updated = Value::Float(target + (source.wrapping_mul(mul) / div) as f64);
                return self.store_binding_value(
                    binding,
                    updated,
                    &format!("Type mismatch on local store for slot {target_index}"),
                );
            }
            (Value::Float(target), ScaledSource::Float(source)) => {
                let updated = Value::Float(target + (source * mul as f64) / div as f64);
                return self.store_binding_value(
                    binding,
                    updated,
                    &format!("Type mismatch on local store for slot {target_index}"),
                );
            }
            (Value::Int(target), ScaledSource::Float(source)) => {
                let updated = Value::Float(*target as f64 + (source * mul as f64) / div as f64);
                return self.store_binding_value(
                    binding,
                    updated,
                    &format!("Type mismatch on local store for slot {target_index}"),
                );
            }
            _ => {}
        }

        let scaled = match source {
            ScaledSource::Int(value) => Value::Int(value.wrapping_mul(mul) / div),
            ScaledSource::Float(value) => Value::Float((value * mul as f64) / div as f64),
            ScaledSource::Other(other) => {
                let multiplied = self.apply_binary_values(other, Value::Int(mul), "mul")?;
                self.apply_binary_values(multiplied, Value::Int(div), "div")?
            }
        };
        let result = self.apply_binary_values(binding.value.clone(), scaled, "add")?;
        self.store_binding_value(
            binding,
            result,
            &format!("Type mismatch on local store for slot {target_index}"),
        )
    }

    fn run_counted_scaled_loop(
        &mut self,
        locals: &mut [Binding],
        index: usize,
        limit: &CompareOperand,
        compare: CompareOp,
        target: usize,
        mul: i64,
        div: i64,
    ) -> Result<(), String> {
        if self.try_run_jit_counted_scaled_loop(locals, index, limit, compare, target, mul, div)? {
            return Ok(());
        }

        loop {
            if !self.compare_local_operand(locals, index, limit, compare)? {
                break;
            }
            self.apply_local_scaled_add(locals, target, index, mul, div)?;
            self.step_local(locals, index, 1)?;
        }
        Ok(())
    }

    fn try_run_jit_counted_scaled_loop(
        &mut self,
        locals: &mut [Binding],
        index: usize,
        limit: &CompareOperand,
        compare: CompareOp,
        target: usize,
        mul: i64,
        div: i64,
    ) -> Result<bool, String> {
        if index == target || !matches!(compare, CompareOp::Lt | CompareOp::Lte) {
            return Ok(false);
        }

        let Some(limit_value) = self.resolve_int_compare_operand(locals, limit)? else {
            return Ok(false);
        };
        let Some((index_binding, target_binding)) = Self::two_bindings_mut(locals, index, target)
        else {
            return Ok(false);
        };

        if !Self::binding_supports_int_loop_jit(index_binding)
            || !Self::binding_supports_int_loop_jit(target_binding)
        {
            return Ok(false);
        }

        let (Value::Int(index_value), Value::Int(target_value)) =
            (&mut index_binding.value, &mut target_binding.value)
        else {
            return Ok(false);
        };

        let Some(kernel) = self.jit.counted_loop(compare, mul, div) else {
            return Ok(false);
        };

        unsafe {
            kernel(
                index_value as *mut i64,
                limit_value,
                target_value as *mut i64,
            );
        }
        Ok(true)
    }

    fn run_counted_random_loop(
        &mut self,
        locals: &mut [Binding],
        index: usize,
        limit: &CompareOperand,
        compare: CompareOp,
        target: usize,
        min: &CompareOperand,
        max: &CompareOperand,
    ) -> Result<(), String> {
        if self.try_run_jit_counted_random_loop(locals, index, limit, compare, target, min, max)? {
            return Ok(());
        }

        loop {
            if !self.compare_local_operand(locals, index, limit, compare)? {
                break;
            }
            let min = self.resolve_random_bound_operand(locals, min, "random min")?;
            let max = self.resolve_random_bound_operand(locals, max, "random max")?;
            let value = self.next_random_value(min, max)?;
            self.apply_local_binary_assign(locals, target, Value::Int(value), "add")?;
            self.step_local(locals, index, 1)?;
        }
        Ok(())
    }

    fn try_run_jit_counted_random_loop(
        &mut self,
        locals: &mut [Binding],
        index: usize,
        limit: &CompareOperand,
        compare: CompareOp,
        target: usize,
        min: &CompareOperand,
        max: &CompareOperand,
    ) -> Result<bool, String> {
        if index == target || !matches!(compare, CompareOp::Lt | CompareOp::Lte) {
            return Ok(false);
        }
        if Self::operand_mentions_local(min, index)
            || Self::operand_mentions_local(max, index)
            || Self::operand_mentions_local(min, target)
            || Self::operand_mentions_local(max, target)
        {
            return Ok(false);
        }

        let Some(limit_value) = self.resolve_int_compare_operand(locals, limit)? else {
            return Ok(false);
        };
        let min_value = self.resolve_random_bound_operand(locals, min, "random min")?;
        let max_value = self.resolve_random_bound_operand(locals, max, "random max")?;
        let _ = Self::random_span(min_value, max_value)?;

        let Some(kernel) = self.jit.counted_random_loop(compare) else {
            return Ok(false);
        };
        let Some((index_binding, target_binding)) = Self::two_bindings_mut(locals, index, target)
        else {
            return Ok(false);
        };

        if !Self::binding_supports_int_loop_jit(index_binding)
            || !Self::binding_supports_int_loop_jit(target_binding)
        {
            return Ok(false);
        }

        let (Value::Int(index_value), Value::Int(target_value)) =
            (&mut index_binding.value, &mut target_binding.value)
        else {
            return Ok(false);
        };

        unsafe {
            kernel(
                index_value as *mut i64,
                limit_value,
                target_value as *mut i64,
                &mut self.random_seed as *mut u64,
                min_value,
                max_value,
            );
        }
        Ok(true)
    }

    fn store_binding_value(
        &self,
        binding: &mut Binding,
        value: Value,
        mismatch_message: &str,
    ) -> Result<(), String> {
        let ty = binding.ty.clone();
        let coerced = self.coerce_if_needed(value, &ty)?;
        if !coerced.matches_type(&ty) {
            return Err(mismatch_message.to_string());
        }
        binding.value = coerced;
        Ok(())
    }

    fn resolve_int_compare_operand(
        &self,
        locals: &[Binding],
        operand: &CompareOperand,
    ) -> Result<Option<i64>, String> {
        match operand {
            CompareOperand::Int(value) => Ok(Some(*value)),
            CompareOperand::Float(_) => Ok(None),
            CompareOperand::Local(index) => match locals.get(*index) {
                Some(Binding {
                    value: Value::Int(value),
                    ..
                }) => Ok(Some(*value)),
                Some(_) => Ok(None),
                None => Err(format!("Local slot {index} not found")),
            },
        }
    }

    fn resolve_random_bound_operand(
        &self,
        locals: &[Binding],
        operand: &CompareOperand,
        name: &str,
    ) -> Result<i64, String> {
        match operand {
            CompareOperand::Int(value) => Ok(*value),
            CompareOperand::Float(value) => Ok(*value as i64),
            CompareOperand::Local(index) => match locals.get(*index) {
                Some(Binding {
                    value: Value::Int(value),
                    ..
                }) => Ok(*value),
                Some(Binding {
                    value: Value::Float(value),
                    ..
                }) => Ok(*value as i64),
                Some(_) => Err(format!("{name} must be numeric")),
                None => Err(format!("Local slot {index} not found")),
            },
        }
    }

    fn operand_mentions_local(operand: &CompareOperand, index: usize) -> bool {
        matches!(operand, CompareOperand::Local(value) if *value == index)
    }

    fn next_random_value(&mut self, min: i64, max: i64) -> Result<i64, String> {
        let span = Self::random_span(min, max)?;
        self.random_seed = self
            .random_seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1);
        let offset = self.random_seed % span;
        let offset =
            i64::try_from(offset).map_err(|_| "random(min, max) range is too large".to_string())?;
        min.checked_add(offset)
            .ok_or_else(|| "random(min, max) overflowed".to_string())
    }

    fn random_span(min: i64, max: i64) -> Result<u64, String> {
        if max < min {
            return Err("random(min, max) expects max >= min".to_string());
        }
        let span = max
            .checked_sub(min)
            .and_then(|value| value.checked_add(1))
            .ok_or_else(|| "random(min, max) range is too large".to_string())?;
        u64::try_from(span).map_err(|_| "random(min, max) range is too large".to_string())
    }

    fn binding_supports_int_loop_jit(binding: &Binding) -> bool {
        binding.mutable
            && matches!(binding.value, Value::Int(_))
            && matches!(binding.ty, ZType::Any | ZType::Int(IntWidth::Long))
    }

    fn two_bindings_mut<T>(slice: &mut [T], left: usize, right: usize) -> Option<(&mut T, &mut T)> {
        if left == right || left >= slice.len() || right >= slice.len() {
            return None;
        }
        if left < right {
            let (before, after) = slice.split_at_mut(right);
            Some((&mut before[left], &mut after[0]))
        } else {
            let (before, after) = slice.split_at_mut(left);
            Some((&mut after[0], &mut before[right]))
        }
    }

    fn fast_numeric_binary(left: &Value, right: &Value, op: &str) -> Option<Result<Value, String>> {
        match op {
            "add" => match (left, right) {
                (Value::Int(a), Value::Int(b)) => Some(Ok(Value::Int(a.wrapping_add(*b)))),
                (Value::Float(a), Value::Float(b)) => Some(Ok(Value::Float(a + b))),
                (Value::Float(a), Value::Int(b)) => Some(Ok(Value::Float(a + *b as f64))),
                (Value::Int(a), Value::Float(b)) => Some(Ok(Value::Float(*a as f64 + b))),
                _ => None,
            },
            "sub" => match (left, right) {
                (Value::Int(a), Value::Int(b)) => Some(Ok(Value::Int(a.wrapping_sub(*b)))),
                (Value::Float(a), Value::Float(b)) => Some(Ok(Value::Float(a - b))),
                (Value::Float(a), Value::Int(b)) => Some(Ok(Value::Float(a - *b as f64))),
                (Value::Int(a), Value::Float(b)) => Some(Ok(Value::Float(*a as f64 - b))),
                _ => None,
            },
            "mul" => match (left, right) {
                (Value::Int(a), Value::Int(b)) => Some(Ok(Value::Int(a.wrapping_mul(*b)))),
                (Value::Float(a), Value::Float(b)) => Some(Ok(Value::Float(a * b))),
                (Value::Float(a), Value::Int(b)) => Some(Ok(Value::Float(a * *b as f64))),
                (Value::Int(a), Value::Float(b)) => Some(Ok(Value::Float(*a as f64 * b))),
                _ => None,
            },
            "div" => match (left, right) {
                (Value::Int(_), Value::Int(0))
                | (Value::Float(_), Value::Float(0.0))
                | (Value::Float(_), Value::Int(0))
                | (Value::Int(_), Value::Float(0.0)) => Some(Err("Division by zero".to_string())),
                (Value::Int(a), Value::Int(b)) => Some(Ok(Value::Int(a / b))),
                (Value::Float(a), Value::Float(b)) => Some(Ok(Value::Float(a / b))),
                (Value::Float(a), Value::Int(b)) => Some(Ok(Value::Float(a / *b as f64))),
                (Value::Int(a), Value::Float(b)) => Some(Ok(Value::Float(*a as f64 / b))),
                _ => None,
            },
            "mod" => match (left, right) {
                (Value::Int(_), Value::Int(0))
                | (Value::Float(_), Value::Float(0.0))
                | (Value::Float(_), Value::Int(0))
                | (Value::Int(_), Value::Float(0.0)) => Some(Err("Modulo by zero".to_string())),
                (Value::Int(a), Value::Int(b)) => Some(Ok(Value::Int(a % b))),
                (Value::Float(a), Value::Float(b)) => Some(Ok(Value::Float(a % b))),
                (Value::Float(a), Value::Int(b)) => Some(Ok(Value::Float(a % *b as f64))),
                (Value::Int(a), Value::Float(b)) => Some(Ok(Value::Float(*a as f64 % b))),
                _ => None,
            },
            _ => None,
        }
    }

    fn apply_binary_values(&self, left: Value, right: Value, op: &str) -> Result<Value, String> {
        if let Some(result) = Self::fast_numeric_binary(&left, &right, op) {
            return result;
        }

        match op {
            "add" => match (left, right) {
                (Value::String(left), right) => {
                    Ok(Value::String(format!("{left}{}", right.to_string(false))))
                }
                (left, Value::String(right)) => {
                    Ok(Value::String(format!("{}{right}", left.to_string(false))))
                }
                _ => Err("Unsupported operands for '+'".to_string()),
            },
            "sub" => Err("Unsupported operands for '-'".to_string()),
            "mul" => Err("Unsupported operands for '*'".to_string()),
            "div" => Err("Unsupported operands for '/'".to_string()),
            "mod" => Err("Unsupported operands for '%'".to_string()),
            _ => Err(format!("Unknown binary op '{op}'")),
        }
    }

    fn binary_add(&mut self, _location: &SourceLocation) -> Result<Value, String> {
        let right = self.stack.pop().ok_or_else(|| "Missing rhs".to_string())?;
        let left = self.stack.pop().ok_or_else(|| "Missing lhs".to_string())?;
        self.apply_binary_values(left, right, "add")
    }

    fn binary_numeric<F>(
        &mut self,
        _location: &SourceLocation,
        op_name: &str,
        op: F,
    ) -> Result<Value, String>
    where
        F: Fn(f64, f64) -> f64,
    {
        let right = self.stack.pop().ok_or_else(|| "Missing rhs".to_string())?;
        let left = self.stack.pop().ok_or_else(|| "Missing lhs".to_string())?;
        match op_name {
            "sub" => self.apply_binary_values(left, right, "sub"),
            "mul" => self.apply_binary_values(left, right, "mul"),
            _ => match (left, right) {
                (Value::Int(a), Value::Int(b)) => Ok(Value::Int(op(a as f64, b as f64) as i64)),
                (Value::Float(a), Value::Float(b)) => Ok(Value::Float(op(a, b))),
                (Value::Float(a), Value::Int(b)) => Ok(Value::Float(op(a, b as f64))),
                (Value::Int(a), Value::Float(b)) => Ok(Value::Float(op(a as f64, b))),
                _ => Err(format!("Unsupported operands for '{op_name}'")),
            },
        }
    }

    fn binary_div(&mut self, _location: &SourceLocation) -> Result<Value, String> {
        let right = self.stack.pop().ok_or_else(|| "Missing rhs".to_string())?;
        let left = self.stack.pop().ok_or_else(|| "Missing lhs".to_string())?;
        self.apply_binary_values(left, right, "div")
    }

    fn binary_mod(&mut self, _location: &SourceLocation) -> Result<Value, String> {
        let right = self.stack.pop().ok_or_else(|| "Missing rhs".to_string())?;
        let left = self.stack.pop().ok_or_else(|| "Missing lhs".to_string())?;
        self.apply_binary_values(left, right, "mod")
    }

    fn binary_pow(&mut self, _location: &SourceLocation) -> Result<Value, String> {
        let right = self.stack.pop().ok_or_else(|| "Missing rhs".to_string())?;
        let left = self.stack.pop().ok_or_else(|| "Missing lhs".to_string())?;
        match (left, right) {
            (Value::Int(a), Value::Int(b)) if b >= 0 => Ok(Value::Int(a.pow(b as u32))),
            (Value::Float(a), Value::Float(b)) => Ok(Value::Float(a.powf(b))),
            (Value::Float(a), Value::Int(b)) => Ok(Value::Float(a.powf(b as f64))),
            (Value::Int(a), Value::Float(b)) => Ok(Value::Float((a as f64).powf(b))),
            _ => Err("Unsupported operands for '**'".to_string()),
        }
    }

    fn compare_values(&mut self, op: CompareOp) -> Result<bool, String> {
        let right = self.stack.pop().ok_or_else(|| "Missing rhs".to_string())?;
        let left = self.stack.pop().ok_or_else(|| "Missing lhs".to_string())?;
        self.compare_pair(left, right, op)
    }

    fn compare_local_operand(
        &self,
        locals: &[Binding],
        left_index: usize,
        right: &CompareOperand,
        op: CompareOp,
    ) -> Result<bool, String> {
        let left = locals
            .get(left_index)
            .map(|binding| &binding.value)
            .ok_or_else(|| format!("Local slot {left_index} not found"))?;
        let owned_right;
        let right = match right {
            CompareOperand::Local(index) => locals
                .get(*index)
                .map(|binding| &binding.value)
                .ok_or_else(|| format!("Local slot {index} not found"))?,
            CompareOperand::Int(value) => {
                owned_right = Value::Int(*value);
                &owned_right
            }
            CompareOperand::Float(value) => {
                owned_right = Value::Float(*value);
                &owned_right
            }
        };
        self.compare_pair_ref(left, right, op)
    }

    fn compare_pair(&self, left: Value, right: Value, op: CompareOp) -> Result<bool, String> {
        self.compare_pair_ref(&left, &right, op)
    }

    fn compare_pair_ref(&self, left: &Value, right: &Value, op: CompareOp) -> Result<bool, String> {
        match op {
            CompareOp::Eq => Ok(left == right),
            CompareOp::Neq => Ok(left != right),
            CompareOp::Lt | CompareOp::Gt | CompareOp::Lte | CompareOp::Gte => {
                match (left, right) {
                    (Value::Int(left), Value::Int(right)) => Ok(match op {
                        CompareOp::Lt => left < right,
                        CompareOp::Gt => left > right,
                        CompareOp::Lte => left <= right,
                        CompareOp::Gte => left >= right,
                        CompareOp::Eq | CompareOp::Neq => unreachable!(),
                    }),
                    (Value::Float(left), Value::Float(right)) => Ok(match op {
                        CompareOp::Lt => left < right,
                        CompareOp::Gt => left > right,
                        CompareOp::Lte => left <= right,
                        CompareOp::Gte => left >= right,
                        CompareOp::Eq | CompareOp::Neq => unreachable!(),
                    }),
                    (Value::Float(left), Value::Int(right)) => Ok(match op {
                        CompareOp::Lt => *left < *right as f64,
                        CompareOp::Gt => *left > *right as f64,
                        CompareOp::Lte => *left <= *right as f64,
                        CompareOp::Gte => *left >= *right as f64,
                        CompareOp::Eq | CompareOp::Neq => unreachable!(),
                    }),
                    (Value::Int(left), Value::Float(right)) => Ok(match op {
                        CompareOp::Lt => (*left as f64) < *right,
                        CompareOp::Gt => (*left as f64) > *right,
                        CompareOp::Lte => (*left as f64) <= *right,
                        CompareOp::Gte => (*left as f64) >= *right,
                        CompareOp::Eq | CompareOp::Neq => unreachable!(),
                    }),
                    _ => Err("Comparison expects numeric operands".to_string()),
                }
            }
        }
    }

    fn call_extern(&mut self, handle: &ExternFuncHandle, args: &[Value]) -> Result<Value, String> {
        self.ensure_ffi_library(&handle.lib)?;

        if !handle.params.is_empty() && handle.params.len() != args.len() {
            return Err(format!(
                "Extern '{}' expected {} args, got {}",
                handle.alias,
                handle.params.len(),
                args.len()
            ));
        }

        let mut owned = OwnedFfiArgs::default();
        if args.len() > 16 {
            return Err("Too many args for FFI call".to_string());
        }
        let mut raw_storage = [0usize; 16];
        for (index, arg) in args.iter().enumerate() {
            let declared_ty = handle.params.get(index).cloned().unwrap_or(ZType::Any);
            let coerced = self.coerce_if_needed(arg.clone(), &declared_ty)?;
            if !coerced.matches_type(&declared_ty) {
                return Err(format!(
                    "Extern arg {} does not match {}",
                    index + 1,
                    declared_ty.display_name()
                ));
            }
            raw_storage[index] = self.to_ffi_value_typed(&coerced, &declared_ty, &mut owned)?;
        }
        let raw_args = &raw_storage[..args.len()];
        let symbol = self.resolve_extern_symbol(handle)?;

        unsafe {
            match symbol {
                CachedExternSymbol::Void(symbol) => {
                    self.call_variadic::<()>(symbol, raw_args)?;
                    Ok(Value::Null)
                }
                CachedExternSymbol::Bool(symbol) => {
                    let result = self.call_variadic(symbol, raw_args)?;
                    Ok(Value::Bool(result != 0))
                }
                CachedExternSymbol::Float(symbol) => {
                    let result = self.call_variadic(symbol, raw_args)?;
                    Ok(Value::Float(result))
                }
                CachedExternSymbol::Ptr(symbol) => {
                    let result = self.call_variadic(symbol, raw_args)?;
                    Ok(Value::Ptr(result))
                }
                CachedExternSymbol::Int(symbol) => {
                    let result = self.call_variadic(symbol, raw_args)?;
                    Ok(Value::Int(result))
                }
            }
        }
    }

    fn resolve_extern_symbol(
        &mut self,
        handle: &ExternFuncHandle,
    ) -> Result<CachedExternSymbol, String> {
        let key = ExternSymbolKey {
            lib: handle.lib.clone(),
            name: handle.original_name.clone(),
            kind: Self::extern_return_kind(&handle.return_type),
        };
        if let Some(symbol) = self.ffi_symbols.get(&key).copied() {
            return Ok(symbol);
        }

        let library = self
            .ffi_libs
            .get(&handle.lib)
            .cloned()
            .ok_or_else(|| "Failed to cache FFI library".to_string())?;
        let symbol = unsafe {
            match key.kind {
                ExternReturnKind::Void => {
                    let symbol = library
                        .get::<unsafe extern "C" fn(...)>(handle.original_name.as_bytes())
                        .map_err(|err| err.to_string())?;
                    CachedExternSymbol::Void(*symbol)
                }
                ExternReturnKind::Bool => {
                    let symbol = library
                        .get::<unsafe extern "C" fn(...) -> i32>(handle.original_name.as_bytes())
                        .map_err(|err| err.to_string())?;
                    CachedExternSymbol::Bool(*symbol)
                }
                ExternReturnKind::Float => {
                    let symbol = library
                        .get::<unsafe extern "C" fn(...) -> f64>(handle.original_name.as_bytes())
                        .map_err(|err| err.to_string())?;
                    CachedExternSymbol::Float(*symbol)
                }
                ExternReturnKind::Ptr => {
                    let symbol = library
                        .get::<unsafe extern "C" fn(...) -> usize>(handle.original_name.as_bytes())
                        .map_err(|err| err.to_string())?;
                    CachedExternSymbol::Ptr(*symbol)
                }
                ExternReturnKind::Int => {
                    let symbol = library
                        .get::<unsafe extern "C" fn(...) -> i64>(handle.original_name.as_bytes())
                        .map_err(|err| err.to_string())?;
                    CachedExternSymbol::Int(*symbol)
                }
            }
        };
        self.ffi_symbols.insert(key, symbol);
        Ok(symbol)
    }

    fn extern_return_kind(return_type: &ZType) -> ExternReturnKind {
        match return_type {
            ZType::Void => ExternReturnKind::Void,
            ZType::Bool => ExternReturnKind::Bool,
            ZType::Float(_) => ExternReturnKind::Float,
            ZType::Ptr => ExternReturnKind::Ptr,
            _ => ExternReturnKind::Int,
        }
    }

    unsafe fn call_variadic<R: Copy>(
        &self,
        symbol: unsafe extern "C" fn(...) -> R,
        raw_args: &[usize],
    ) -> Result<R, String> {
        let result = match raw_args.len() {
            0 => unsafe { symbol() },
            1 => unsafe { symbol(raw_args[0]) },
            2 => unsafe { symbol(raw_args[0], raw_args[1]) },
            3 => unsafe { symbol(raw_args[0], raw_args[1], raw_args[2]) },
            4 => unsafe { symbol(raw_args[0], raw_args[1], raw_args[2], raw_args[3]) },
            5 => unsafe {
                symbol(
                    raw_args[0],
                    raw_args[1],
                    raw_args[2],
                    raw_args[3],
                    raw_args[4],
                )
            },
            6 => unsafe {
                symbol(
                    raw_args[0],
                    raw_args[1],
                    raw_args[2],
                    raw_args[3],
                    raw_args[4],
                    raw_args[5],
                )
            },
            7 => unsafe {
                symbol(
                    raw_args[0],
                    raw_args[1],
                    raw_args[2],
                    raw_args[3],
                    raw_args[4],
                    raw_args[5],
                    raw_args[6],
                )
            },
            8 => unsafe {
                symbol(
                    raw_args[0],
                    raw_args[1],
                    raw_args[2],
                    raw_args[3],
                    raw_args[4],
                    raw_args[5],
                    raw_args[6],
                    raw_args[7],
                )
            },
            9 => unsafe {
                symbol(
                    raw_args[0],
                    raw_args[1],
                    raw_args[2],
                    raw_args[3],
                    raw_args[4],
                    raw_args[5],
                    raw_args[6],
                    raw_args[7],
                    raw_args[8],
                )
            },
            10 => unsafe {
                symbol(
                    raw_args[0],
                    raw_args[1],
                    raw_args[2],
                    raw_args[3],
                    raw_args[4],
                    raw_args[5],
                    raw_args[6],
                    raw_args[7],
                    raw_args[8],
                    raw_args[9],
                )
            },
            11 => unsafe {
                symbol(
                    raw_args[0],
                    raw_args[1],
                    raw_args[2],
                    raw_args[3],
                    raw_args[4],
                    raw_args[5],
                    raw_args[6],
                    raw_args[7],
                    raw_args[8],
                    raw_args[9],
                    raw_args[10],
                )
            },
            12 => unsafe {
                symbol(
                    raw_args[0],
                    raw_args[1],
                    raw_args[2],
                    raw_args[3],
                    raw_args[4],
                    raw_args[5],
                    raw_args[6],
                    raw_args[7],
                    raw_args[8],
                    raw_args[9],
                    raw_args[10],
                    raw_args[11],
                )
            },
            13 => unsafe {
                symbol(
                    raw_args[0],
                    raw_args[1],
                    raw_args[2],
                    raw_args[3],
                    raw_args[4],
                    raw_args[5],
                    raw_args[6],
                    raw_args[7],
                    raw_args[8],
                    raw_args[9],
                    raw_args[10],
                    raw_args[11],
                    raw_args[12],
                )
            },
            14 => unsafe {
                symbol(
                    raw_args[0],
                    raw_args[1],
                    raw_args[2],
                    raw_args[3],
                    raw_args[4],
                    raw_args[5],
                    raw_args[6],
                    raw_args[7],
                    raw_args[8],
                    raw_args[9],
                    raw_args[10],
                    raw_args[11],
                    raw_args[12],
                    raw_args[13],
                )
            },
            15 => unsafe {
                symbol(
                    raw_args[0],
                    raw_args[1],
                    raw_args[2],
                    raw_args[3],
                    raw_args[4],
                    raw_args[5],
                    raw_args[6],
                    raw_args[7],
                    raw_args[8],
                    raw_args[9],
                    raw_args[10],
                    raw_args[11],
                    raw_args[12],
                    raw_args[13],
                    raw_args[14],
                )
            },
            16 => unsafe {
                symbol(
                    raw_args[0],
                    raw_args[1],
                    raw_args[2],
                    raw_args[3],
                    raw_args[4],
                    raw_args[5],
                    raw_args[6],
                    raw_args[7],
                    raw_args[8],
                    raw_args[9],
                    raw_args[10],
                    raw_args[11],
                    raw_args[12],
                    raw_args[13],
                    raw_args[14],
                    raw_args[15],
                )
            },
            _ => return Err("Too many args for FFI call".to_string()),
        };
        Ok(result)
    }

    fn to_ffi_value_typed(
        &self,
        value: &Value,
        ty: &ZType,
        owned: &mut OwnedFfiArgs,
    ) -> Result<usize, String> {
        match (ty, value) {
            (_, Value::Null) => Ok(0),
            (ZType::Bool, Value::Bool(value)) => Ok(usize::from(*value)),
            (ZType::Ptr, Value::Ptr(value)) => Ok(*value),
            (ZType::Ptr, Value::Int(value)) => Ok(*value as usize),
            (ZType::Int(_), Value::Int(value)) => Ok(*value as usize),
            (ZType::Float(_), Value::Float(value)) => Ok(*value as f64 as i64 as usize),
            (ZType::Float(_), Value::Int(value)) => Ok(*value as usize),
            (ZType::String(_), Value::String(value)) => {
                let c_string = CString::new(value.clone()).map_err(|err| err.to_string())?;
                let ptr = c_string.as_ptr() as usize;
                owned.strings.push(c_string);
                Ok(ptr)
            }
            (ZType::Named(_), Value::Struct(name, fields)) => {
                let Some(template) = self.struct_templates.get(name) else {
                    return Err(format!("Unknown struct '{name}' for FFI"));
                };
                let bytes = self.encode_struct(template, &fields.borrow(), owned)?;
                owned.buffers.push(bytes);
                Ok(owned.buffers.last().unwrap().as_ptr() as usize)
            }
            (_, Value::Ptr(value)) => Ok(*value),
            (_, Value::Int(value)) => Ok(*value as usize),
            (_, Value::Bool(value)) => Ok(usize::from(*value)),
            (_, Value::Float(value)) => Ok(*value as f64 as i64 as usize),
            _ => Ok(0),
        }
    }

    fn encode_struct(
        &self,
        template: &StructTemplate,
        fields: &HashMap<String, Value>,
        owned: &mut OwnedFfiArgs,
    ) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        for field in &template.fields {
            let value = fields.get(&field.name).cloned().unwrap_or_else(|| {
                self.default_value_for_type(&field.ty)
                    .unwrap_or(Value::Null)
            });
            match (&field.ty, value) {
                (ZType::Int(IntWidth::Short), Value::Int(value)) => {
                    bytes.extend_from_slice(&(value as i16).to_le_bytes())
                }
                (ZType::Int(IntWidth::Standard), Value::Int(value)) => {
                    bytes.extend_from_slice(&(value as i32).to_le_bytes())
                }
                (ZType::Int(IntWidth::Long), Value::Int(value)) => {
                    bytes.extend_from_slice(&value.to_le_bytes())
                }
                (ZType::Float(FloatWidth::Short), Value::Float(value)) => {
                    bytes.extend_from_slice(&(value as f32).to_le_bytes())
                }
                (ZType::Float(FloatWidth::Short), Value::Int(value)) => {
                    bytes.extend_from_slice(&(value as f32).to_le_bytes())
                }
                (ZType::Float(FloatWidth::Standard), Value::Float(value)) => {
                    bytes.extend_from_slice(&value.to_le_bytes())
                }
                (ZType::Float(FloatWidth::Standard), Value::Int(value)) => {
                    bytes.extend_from_slice(&(value as f64).to_le_bytes())
                }
                (ZType::Float(FloatWidth::Long), Value::Float(value)) => {
                    bytes.extend_from_slice(&value.to_le_bytes());
                    bytes.extend_from_slice(&0u64.to_le_bytes());
                }
                (ZType::Float(FloatWidth::Long), Value::Int(value)) => {
                    bytes.extend_from_slice(&(value as f64).to_le_bytes());
                    bytes.extend_from_slice(&0u64.to_le_bytes());
                }
                (ZType::Bool, Value::Bool(value)) => bytes.push(u8::from(value)),
                (ZType::String(_), Value::String(value)) => {
                    let c_string = CString::new(value).map_err(|err| err.to_string())?;
                    let ptr = c_string.as_ptr() as usize;
                    owned.strings.push(c_string);
                    bytes.extend_from_slice(&ptr.to_le_bytes());
                }
                (ZType::Named(_), Value::Struct(nested_name, nested_fields)) => {
                    let ptr = self.to_ffi_value_typed(
                        &Value::Struct(
                            nested_name,
                            Rc::new(RefCell::new(nested_fields.borrow().clone())),
                        ),
                        &field.ty,
                        owned,
                    )?;
                    bytes.extend_from_slice(&ptr.to_le_bytes());
                }
                (_, Value::Null) => bytes.extend_from_slice(&0usize.to_le_bytes()),
                _ => bytes.extend_from_slice(&0usize.to_le_bytes()),
            }
        }
        Ok(bytes)
    }
}

impl Drop for VM {
    fn drop(&mut self) {
        let _ = self.flush_stdout();
    }
}
