use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IntWidth {
    Short,
    Standard,
    Long,
}

impl IntWidth {
    pub fn bounds(&self) -> (i64, i64) {
        match self {
            IntWidth::Short => (i16::MIN as i64, i16::MAX as i64),
            IntWidth::Standard => (i32::MIN as i64, i32::MAX as i64),
            IntWidth::Long => (i64::MIN, i64::MAX),
        }
    }

    pub fn size_in_bytes(&self) -> usize {
        match self {
            IntWidth::Short => 2,
            IntWidth::Standard => 4,
            IntWidth::Long => 8,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FloatWidth {
    Short,
    Standard,
    Long,
}

impl FloatWidth {
    pub fn size_in_bytes(&self) -> usize {
        match self {
            FloatWidth::Short => 4,
            FloatWidth::Standard => 8,
            FloatWidth::Long => 16,
        }
    }

    pub fn normalize(&self, value: f64) -> f64 {
        match self {
            FloatWidth::Short => (value as f32) as f64,
            FloatWidth::Standard | FloatWidth::Long => value,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StringWidth {
    Short,
    Standard,
    Long,
}

impl StringWidth {
    pub fn max_len(&self) -> Option<usize> {
        match self {
            StringWidth::Short => Some(255),
            StringWidth::Standard => Some(65_535),
            StringWidth::Long => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ZType {
    Null,
    Bool,
    Ptr,
    Int(IntWidth),
    Float(FloatWidth),
    String(StringWidth),
    Array(Box<ZType>),
    Dict(Box<ZType>, Box<ZType>),
    Named(String),
    Void,
    Any,
}

impl ZType {
    pub fn int() -> Self {
        Self::Int(IntWidth::Standard)
    }

    pub fn float() -> Self {
        Self::Float(FloatWidth::Standard)
    }

    pub fn string() -> Self {
        Self::String(StringWidth::Standard)
    }

    pub fn short_int() -> Self {
        Self::Int(IntWidth::Short)
    }

    pub fn long_int() -> Self {
        Self::Int(IntWidth::Long)
    }

    pub fn short_float() -> Self {
        Self::Float(FloatWidth::Short)
    }

    pub fn long_float() -> Self {
        Self::Float(FloatWidth::Long)
    }

    pub fn short_string() -> Self {
        Self::String(StringWidth::Short)
    }

    pub fn long_string() -> Self {
        Self::String(StringWidth::Long)
    }

    pub fn is_numeric(&self) -> bool {
        matches!(self, ZType::Int(_) | ZType::Float(_))
    }

    pub fn display_name(&self) -> String {
        match self {
            ZType::Null => "null".to_string(),
            ZType::Bool => "bool".to_string(),
            ZType::Ptr => "ptr".to_string(),
            ZType::Int(IntWidth::Short) => "shortint".to_string(),
            ZType::Int(IntWidth::Standard) => "int".to_string(),
            ZType::Int(IntWidth::Long) => "longint".to_string(),
            ZType::Float(FloatWidth::Short) => "shortfloat".to_string(),
            ZType::Float(FloatWidth::Standard) => "float".to_string(),
            ZType::Float(FloatWidth::Long) => "longfloat".to_string(),
            ZType::String(StringWidth::Short) => "shortstring".to_string(),
            ZType::String(StringWidth::Standard) => "string".to_string(),
            ZType::String(StringWidth::Long) => "longstring".to_string(),
            ZType::Array(inner) => format!("{}[]", inner.display_name()),
            ZType::Dict(key, value) => {
                format!("dict<{}, {}>", key.display_name(), value.display_name())
            }
            ZType::Named(name) => name.clone(),
            ZType::Void => "void".to_string(),
            ZType::Any => "any".to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StructField {
    pub name: String,
    pub ty: ZType,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StructTemplate {
    pub name: String,
    pub fields: Vec<StructField>,
}

impl StructTemplate {
    pub fn field_type(&self, field_name: &str) -> Option<&ZType> {
        self.fields
            .iter()
            .find(|field| field.name == field_name)
            .map(|field| &field.ty)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnumVariantTemplate {
    pub name: String,
    pub fields: Vec<ZType>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnumTemplate {
    pub name: String,
    pub variants: Vec<EnumVariantTemplate>,
}

impl EnumTemplate {
    pub fn variant(&self, variant_name: &str) -> Option<&EnumVariantTemplate> {
        self.variants
            .iter()
            .find(|variant| variant.name == variant_name)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Literal {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum FilterType {
    Int,
    String,
    Float,
}

#[derive(Clone, Debug)]
pub struct ExternFuncHandle {
    pub lib: String,
    pub original_name: String,
    pub alias: String,
    pub params: Vec<ZType>,
    pub return_type: ZType,
}

#[derive(Clone, Debug)]
pub struct TypedArray {
    pub element_type: ZType,
    pub items: Vec<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DictKey {
    Null,
    Bool(bool),
    Int(i64),
    Float(u64),
    String(String),
}

impl DictKey {
    pub fn from_value(value: &Value) -> Option<Self> {
        match value {
            Value::Null => Some(DictKey::Null),
            Value::Bool(value) => Some(DictKey::Bool(*value)),
            Value::Int(value) => Some(DictKey::Int(*value)),
            Value::Float(value) => Some(DictKey::Float(value.to_bits())),
            Value::String(value) => Some(DictKey::String(value.clone())),
            _ => None,
        }
    }

    pub fn to_value(&self) -> Value {
        match self {
            DictKey::Null => Value::Null,
            DictKey::Bool(value) => Value::Bool(*value),
            DictKey::Int(value) => Value::Int(*value),
            DictKey::Float(bits) => Value::Float(f64::from_bits(*bits)),
            DictKey::String(value) => Value::String(value.clone()),
        }
    }

    pub fn render(&self, raw_float: bool) -> String {
        self.to_value().to_string(raw_float)
    }
}

#[derive(Clone, Debug)]
pub struct TypedDict {
    pub key_type: ZType,
    pub value_type: ZType,
    pub items: HashMap<DictKey, Value>,
}

#[derive(Clone, Debug)]
pub enum Value {
    Null,
    Bool(bool),
    Ptr(usize),
    Int(i64),
    Float(f64),
    String(String),
    Array(Rc<RefCell<TypedArray>>),
    Dict(Rc<RefCell<TypedDict>>),
    Struct(String, Rc<RefCell<HashMap<String, Value>>>),
    StructType(String),
    Enum(String, String, Rc<Vec<Value>>),
    EnumType(String),
    EnumVariantCtor(String, String),
    Unit(String),
    Func(String),
    ExternFunc(ExternFuncHandle),
    Filter(FilterType, usize),
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Ptr(a), Value::Ptr(b)) => a == b,
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a == b,
            (Value::String(a), Value::String(b)) => a == b,
            (
                Value::Enum(left_enum, left_variant, left_fields),
                Value::Enum(right_enum, right_variant, right_fields),
            ) => {
                left_enum == right_enum
                    && left_variant == right_variant
                    && left_fields.as_ref() == right_fields.as_ref()
            }
            (Value::Int(i), Value::Bool(b)) => (*i != 0) == *b,
            (Value::Bool(b), Value::Int(i)) => (*i != 0) == *b,
            _ => false,
        }
    }
}

impl Value {
    pub fn default_for(ty: &ZType) -> Self {
        match ty {
            ZType::Null => Value::Null,
            ZType::Bool => Value::Bool(false),
            ZType::Ptr => Value::Ptr(0),
            ZType::Int(_) => Value::Int(0),
            ZType::Float(_) => Value::Float(0.0),
            ZType::String(_) => Value::String(String::new()),
            ZType::Array(inner) => Value::Array(Rc::new(RefCell::new(TypedArray {
                element_type: inner.as_ref().clone(),
                items: Vec::new(),
            }))),
            ZType::Dict(key, value) => Value::Dict(Rc::new(RefCell::new(TypedDict {
                key_type: key.as_ref().clone(),
                value_type: value.as_ref().clone(),
                items: HashMap::new(),
            }))),
            _ => Value::Null,
        }
    }

    pub fn runtime_type(&self) -> ZType {
        match self {
            Value::Null => ZType::Null,
            Value::Bool(_) => ZType::Bool,
            Value::Ptr(_) => ZType::Ptr,
            Value::Int(_) => ZType::int(),
            Value::Float(_) => ZType::float(),
            Value::String(_) => ZType::string(),
            Value::Array(items) => ZType::Array(Box::new(items.borrow().element_type.clone())),
            Value::Dict(items) => {
                let items = items.borrow();
                ZType::Dict(
                    Box::new(items.key_type.clone()),
                    Box::new(items.value_type.clone()),
                )
            }
            Value::Struct(name, _) | Value::StructType(name) => ZType::Named(name.clone()),
            Value::Enum(name, _, _) | Value::EnumType(name) | Value::EnumVariantCtor(name, _) => {
                ZType::Named(name.clone())
            }
            Value::Unit(name) => ZType::Named(name.clone()),
            Value::Func(_) | Value::ExternFunc(_) | Value::Filter(_, _) => ZType::Any,
        }
    }

    pub fn matches_type(&self, ty: &ZType) -> bool {
        match (self, ty) {
            (_, ZType::Any) => true,
            (Value::Null, ZType::Null) => true,
            (Value::Null, ZType::Ptr) => true,
            (Value::Null, ZType::Array(_)) => true,
            (Value::Null, ZType::Dict(_, _)) => true,
            (Value::Null, ZType::Named(_)) => true,
            (Value::Bool(_), ZType::Bool) => true,
            (Value::Ptr(_), ZType::Ptr) => true,
            (Value::Int(_), ZType::Int(_)) => true,
            (Value::Float(_), ZType::Float(_)) => true,
            (Value::Int(_), ZType::Float(_)) => true,
            (Value::String(_), ZType::String(_)) => true,
            (Value::Array(items), ZType::Array(expected)) => {
                let element_type = items.borrow().element_type.clone();
                element_type == ZType::Any || &element_type == expected.as_ref()
            }
            (Value::Dict(items), ZType::Dict(expected_key, expected_value)) => {
                let items = items.borrow();
                (items.key_type == ZType::Any || items.key_type == expected_key.as_ref().clone())
                    && (items.value_type == ZType::Any
                        || items.value_type == expected_value.as_ref().clone())
            }
            (Value::Struct(name, _), ZType::Named(expected))
            | (Value::StructType(name), ZType::Named(expected))
            | (Value::Enum(name, _, _), ZType::Named(expected))
            | (Value::EnumType(name), ZType::Named(expected))
            | (Value::EnumVariantCtor(name, _), ZType::Named(expected)) => name == expected,
            _ => false,
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Value::Bool(value) => *value,
            Value::Ptr(value) => *value != 0,
            Value::Int(value) => *value != 0,
            Value::Float(value) => *value != 0.0,
            Value::Null => false,
            Value::String(value) => !value.is_empty(),
            _ => true,
        }
    }

    pub fn to_string(&self, raw_float: bool) -> String {
        match self {
            Value::Null => "null".to_string(),
            Value::Bool(value) => value.to_string(),
            Value::Ptr(value) => format!("0x{value:X}"),
            Value::Int(value) => value.to_string(),
            Value::Float(value) => {
                if raw_float {
                    value.to_string()
                } else {
                    format!("{value:.4}")
                        .trim_end_matches('0')
                        .trim_end_matches('.')
                        .to_string()
                }
            }
            Value::String(value) => value.clone(),
            Value::Array(items) => {
                let rendered: Vec<String> = items
                    .borrow()
                    .items
                    .iter()
                    .map(|value| value.to_string(raw_float))
                    .collect();
                format!("[{}]", rendered.join(", "))
            }
            Value::Dict(items) => {
                let rendered: Vec<String> = items
                    .borrow()
                    .items
                    .iter()
                    .map(|(key, value)| {
                        format!("{}: {}", key.render(raw_float), value.to_string(raw_float))
                    })
                    .collect();
                format!("{{{}}}", rendered.join(", "))
            }
            Value::Struct(name, fields) => {
                let rendered: Vec<String> = fields
                    .borrow()
                    .iter()
                    .map(|(key, value)| format!("{key}: {}", value.to_string(raw_float)))
                    .collect();
                format!("{name} {{{}}}", rendered.join(", "))
            }
            Value::StructType(name) => format!("<struct {name}>"),
            Value::Enum(name, variant, fields) => {
                if fields.is_empty() {
                    format!("{name}.{variant}")
                } else {
                    let rendered = fields
                        .iter()
                        .map(|value| value.to_string(raw_float))
                        .collect::<Vec<_>>();
                    format!("{name}.{variant}({})", rendered.join(", "))
                }
            }
            Value::EnumType(name) => format!("<enum {name}>"),
            Value::EnumVariantCtor(name, variant) => format!("<enum ctor {name}.{variant}>"),
            Value::Unit(name) => format!("<unit {name}>"),
            Value::Func(name) => format!("<fn {name}>"),
            Value::ExternFunc(handle) => {
                format!("<extern fn {} from {}>", handle.alias, handle.lib)
            }
            Value::Filter(_, _) => "<filter>".to_string(),
        }
    }
}
