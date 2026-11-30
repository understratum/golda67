//! Source synthesis for deterministic, zero-allocation little-endian encoders.
//! Strings/slices carry an eight-byte length prefix. No pointers or padding leak.
use crate::ast::Type;

pub fn encoded_len(ty: &Type, value: &str) -> Result<String, String> {
    Ok(match ty {
        Type::Int(_) | Type::Float(_) | Type::Enum(_) => "8".into(),
        Type::BitInt { bits, .. } => ((*bits as usize + 7) / 8).to_string(),
        Type::F32 => "4".into(),
        Type::Bool => "1".into(),
        Type::Str => format!("(8 + str_len({value}))"),
        Type::Struct(_) => format!("{value}.binary_len()"),
        Type::Array(elem,n) => {
            let mut parts = Vec::new();
            if *n > 1024 { return Err("Binary derive array exceeds 1024 elements".into()); }
            for i in 0..*n { parts.push(encoded_len(elem,&format!("{value}[{i}]"))?); }
            if parts.is_empty() { "0".into() } else { format!("({})",parts.join(" + ")) }
        }
        Type::Slice { .. } => return Err("Binary derive of slices requires an explicit encoder impl".into()),
        _ => return Err(format!("Binary derive cannot encode {}",ty.display()))
    })
}

fn write_word(value: &str, width: usize, id: &mut usize) -> String {
    let n = *id; *id += 1;
    let mut src = format!("let __word{n} = {value}\n");
    for byte in 0..width {
        src.push_str(&format!("out[pos] = @int_cast(u8, (__word{n} >> {}) & 255)\npos = pos + 1\n",byte*8));
    }
    src
}

pub fn encode_value(ty: &Type, value: &str, id: &mut usize) -> Result<String, String> {
    Ok(match ty {
        Type::Int(_) => write_word(value,8,id),
        Type::Enum(_) => write_word(&format!("@variant_tag({value})"),8,id),
        Type::BitInt { bits, .. } => write_word(&format!("@int_cast(int, {value})"),(*bits as usize+7)/8,id),
        Type::Bool => write_word(&format!("@select({value}, 1, 0)"),1,id),
        Type::Float(_) => write_word(&format!("@bit_cast(int, {value})"),8,id),
        // `@bit_cast` has a 64-bit float ABI, so normalize f32 to its stored bits explicitly.
        Type::F32 => return Err("Binary derive of f32 needs an explicit encoder impl".into()),
        Type::Str => {
            let n = *id; *id += 1;
            let mut s = write_word(&format!("str_len({value})"),8,id);
            s.push_str(&format!("let mut __i{n} = 0\nwhile __i{n} < str_len({value}) {{\nout[pos] = @int_cast(u8, str_byte_at({value}, __i{n}))\npos = pos + 1\n__i{n} = __i{n} + 1\n}}\n"));
            s
        }
        Type::Struct(_) => {
            let n = *id; *id += 1;
            format!("let __written{n} = {value}.write_binary(out.slice(pos, out.len()))\nif __written{n} < 0 {{ return -1 }}\npos = pos + __written{n}\n")
        }
        Type::Array(elem,len) => {
            if *len > 1024 { return Err("Binary derive array exceeds 1024 elements".into()); }
            let mut s = String::new();
            for i in 0..*len { s.push_str(&encode_value(elem,&format!("{value}[{i}]"),id)?); }
            s
        }
        _ => return Err(format!("Binary derive cannot encode {}",ty.display()))
    })
}

/// Returns methods to splice into an inherent impl. `wire_size` remains ABI size;
/// `binary_len` is the actual encoded size (may depend on string lengths).
pub fn struct_encoder(fields: &[(String, String, Option<Type>)]) -> Result<String,String> {
    let mut lens = Vec::new();
    let mut writes = String::new();
    let mut id = 0;
    for (f,_,t) in fields {
        let Some(t) = t else { return Err("generic Binary derive requires a concrete encoder impl".into()); };
        let v = format!("self.{f}");
        lens.push(encoded_len(t,&v)?);
        writes.push_str(&encode_value(t,&v,&mut id)?);
    }
    let size = if lens.is_empty() { "0".into() } else { lens.join(" + ") };
    Ok(format!("fn binary_len(self) -> int {{ return {size} }}\nfn write_binary(self, out: &mut [u8]) -> int {{\nif out.len() < self.binary_len() {{ return -1 }}\nlet mut pos = 0\n{writes}return pos\n}}\n"))
}

pub fn enum_encoder(name: &str, adt: Option<&crate::adt_generics::AdtDef>) -> Result<String,String> {
    let mut id = 0;
    let tag_write = write_word("@variant_tag(self)",8,&mut id);
    let Some(adt) = adt else {
        return Ok(format!("fn binary_len(self) -> int {{ return 8 }}\nfn write_binary(self, out: &mut [u8]) -> int {{\nif out.len() < 8 {{ return -1 }}\nlet mut pos = 0\n{tag_write}return pos\n}}\n"));
    };
    let mut lens = String::new();
    let mut writes = String::new();
    for v in &adt.variants {
        let mut binds = Vec::new(); let mut ls = vec!["8".to_string()]; let mut ws = String::new();
        for (i,t) in v.payload_tys.iter().enumerate() {
            let b = format!("__payload{i}");
            ls.push(encoded_len(t,&b)?);
            ws.push_str(&encode_value(t,&b,&mut id)?);
            binds.push(b);
        }
        let pat = if binds.is_empty() { format!("{name}::{}",v.name) } else { format!("{name}::{}({})",v.name,binds.join(", ")) };
        lens.push_str(&format!("{pat} => {},\n",ls.join(" + ")));
        writes.push_str(&format!("{pat} => {{\n{ws} }},\n"));
    }
    Ok(format!("fn binary_len(self) -> int {{ return match self {{\n{lens}}} }}\nfn write_binary(self, out: &mut [u8]) -> int {{\nif out.len() < self.binary_len() {{ return -1 }}\nlet mut pos = 0\n{tag_write}match self {{\n{writes}}}\nreturn pos\n}}\n"))
}
