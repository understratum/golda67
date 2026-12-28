#![forbid(unsafe_code)]
//! Temporary B0 harness: byte/string views and Golda caller-buffer source reads.
use golda::{ast::{OptTier,TargetOs,SirExpr,SirStmt},cpu::CpuFeatures,stdlib::StdFn};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
const LIB:&str=include_str!("../runtime/host/linux_source_io.gld");
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)}

#[test]
fn byte_string_contracts_nominal_encoding_and_target_capabilities(){
    let f=StdFn::BytesAsStr;assert_eq!(StdFn::resolve(Some("str"),"bytes_as_str"),Some(f));assert!(StdFn::all_names().contains(&"bytes_as_str"));assert!(f.is_pure());assert!(!f.requires_linux_host());assert!(f.eval_comptime(&[]).is_none());
    for expr in ["bytes_as_str()","bytes_as_str(1)","bytes_as_str(\"x\")","bytes_as_str(&bytes,1)"]{assert!(compile(&format!("fn main()->int{{let bytes:[u8;1]=[u8(1)]\nlet s={expr}\nreturn 0}}"),OptTier::O0,TargetOs::LinuxX86_64).is_err());}
    for ty in ["i8","u1","u7","u16","int","bool"]{let zero=if ty=="bool"{"false"}else{"0"};assert!(compile(&format!("fn main()->int{{let bytes:[{ty};1]=[{zero};1]\nreturn len(bytes_as_str(&bytes))}}"),OptTier::O0,TargetOs::LinuxX86_64).is_err());}
    assert!(!StdFn::Utf8IsValid.x86_runtime_supported());
    let mut raw=golda::compile_to_sir_with_tier("fn main()->int{return 0}",OptTier::O0).unwrap();
    raw.funcs[0].body=vec![SirStmt::Expr(SirExpr::StdCall{func:StdFn::Utf8IsValid,args:vec![SirExpr::StrId(0)]}),SirStmt::Return(Some(SirExpr::Int(0)))];
    raw.strings.push("text".to_string());
    golda::sir_verify::verify_program(&raw).unwrap();
    assert_eq!(golda::sir_verify::verify_target(&raw,TargetOs::LinuxX86_64).err().unwrap().code,"E0902");
    let src="fn main()->int{let bytes:[u8;1]=[u8(65)]\nreturn len(bytes_as_str(&bytes))-1}";
    for tier in TIERS{let win=compile(src,tier,TargetOs::WindowsX86_64).unwrap();assert_eq!(&win.bytes[..2],b"MZ");for target in [TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{assert_eq!(compile(src,tier,target).err().unwrap().code,"E0902");}}
}

#[test]
fn byte_string_views_cannot_escape_uninitialized_storage_or_bypass_shared_freeze(){
    for tier in TIERS{for source in [
        "fn bad()->str{let data:[u8;1]=[u8(65)]\nreturn bytes_as_str(&data)}\nfn main()->int{return 0}",
        "fn view(data:&[u8])->Result[str,int]{return Ok(bytes_as_str(data))}\nfn bad()->Result[str,int]{let data:[u8;1]=[u8(65)]\nreturn view(&data)}\nfn main()->int{return 0}",
        "fn main()->int{let mut data:[u8;1]=[u8(65)]\nlet s=bytes_as_str(&mut data)\ndata[0]=u8(66)\nreturn str_byte_at(s,0)}",
        "fn view(data:&[u8])->str{return bytes_as_str(data)}\nfn main()->int{let mut data:[u8;1]=[u8(65)]\nlet s=view(&mut data)\ndata[0]=u8(66)\nreturn str_byte_at(s,0)}",
        "fn main()->int{let mut bytes:[u8;1]=[u8(65)]\nlet data:&mut[u8]=&mut bytes\nlet text=bytes_as_str(data)\nlet ptr=fat_ptr_raw_ptr(text)\nlet writable:&mut[u8]=fat_ptr_make(ptr,len(text))\nwritable[0]=u8(66)\nreturn 0}",
    ]{assert!(compile(source,tier,TargetOs::LinuxX86_64).is_err(),"{source}");}}
    for tier in TIERS {
        for helper in ["fn view(data:&[u8])->str{let text=bytes_as_str(data)\nassert(str_byte_at(text,0)==65)\nreturn text}",LIB] {
            let call=if helper==LIB {"host_source_validate(&data,1).unwrap_or(\"\")"}else{"view(&data)"};
            let source=format!("{helper}\nfn main()->int{{let mut data:[u8;1]=[u8(65)]\nlet text={call}\ndata[0]=u8(66)\nreturn str_byte_at(text,0)}}");
            let error=compile(&source,tier,TargetOs::LinuxX86_64).err().expect("a live returned view must freeze its source");
            assert_eq!(error.code,"E0901","{source}");assert!(error.title.contains("shared reference"),"{error:?}");
            let source=format!("{helper}\nfn bad()->str{{let data:[u8;1]=[u8(65)]\nreturn {call}}}\nfn main()->int{{return 0}}");
            assert!(compile(&source,tier,TargetOs::LinuxX86_64).is_err(),"{source}");
            if helper==LIB {let source=format!("{LIB}\nfn bad()->Result[str,int]{{let data:[u8;1]=[u8(65)]\nreturn host_source_validate(&data,1)}}\nfn main()->int{{return 0}}");assert!(compile(&source,tier,TargetOs::LinuxX86_64).is_err(),"aggregate local escape");}
        }
    }
    let source="fn main()->int{let data:[u8;1]=[u8(65)]\nreturn len(bytes_as_str(&data))}";let mut p=golda::frontend::SinglePassCompiler::new(source,TargetOs::LinuxX86_64).compile_unoptimized().unwrap();golda::sir_verify::verify_program(&p).unwrap();p.funcs[0].body.retain(|s|!matches!(s,SirStmt::Let{init:SirExpr::ArrayLit{..}|SirExpr::ArrayRepeat{..},..}));assert!(golda::sir_verify::verify_program(&p).is_err());
    let mut p=golda::compile_to_sir_with_tier("fn main()->int{return 0}",OptTier::O0).unwrap();p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::StdCall{func:StdFn::BytesAsStr,args:vec![]}))];assert!(golda::sir_verify::verify_program(&p).is_err());
}

#[test]
fn concrete_memory_oracle_independently_observes_all_byte_values(){
    let values=(0..256).map(|n|format!("u8({n})")).collect::<Vec<_>>().join(",");let source=format!("fn main()->int{{let bytes:[u8;256]=[{values}]\nlet text=bytes_as_str(&bytes)\nassert(len(text)==256)\nfor i in 0..256{{assert(str_byte_at(text,i)==i)}}\nreturn 37}}");let p=golda::frontend::SinglePassCompiler::new(&source,TargetOs::LinuxX86_64).compile_unoptimized().unwrap();golda::sir_verify::verify_program(&p).unwrap();assert_eq!(golda::memory_oracle::execute(&p,&[],Default::default()).unwrap().return_code,37);
    assert!(matches!(golda::reference_eval::evaluate(&p,"main",&[],&mut 100000),Err(golda::reference_eval::EvalError::Unsupported)));let vm=golda::oracle_vm::PreparedProgram::new(&p).unwrap();assert!(matches!(vm.execute("main",&[],&mut 100000,&mut golda::oracle_vm::Scratch::default()),Err(golda::reference_eval::EvalError::Unsupported)));
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native{
    use super::*;
    use std::{path::{Path,PathBuf},process::{Command,Output,Stdio},os::unix::{fs::PermissionsExt,ffi::OsStringExt},io::Write,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("golda_source_io_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir_all(&p).unwrap();Self(p)}}impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    fn exe(bytes:&[u8],path:&Path){std::fs::write(path,bytes).unwrap();std::fs::set_permissions(path,std::fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(cmd:&mut Command)->Output{
        let path = cmd.get_program().to_os_string();
        crate::spawn::try_output_command(cmd, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{error}"))
    }
    fn ok(r:Output){assert_eq!(r.status.code(),Some(0),"stdout={:?}, stderr={:?}",r.stdout,r.stderr);}
    fn build(src:&str,path:&Path,tier:OptTier){exe(&compile(src,tier,TargetOs::LinuxX86_64).unwrap().bytes,path);}
    fn probe(tier:OptTier)->golda::BuildArtifact{golda::compile_file_with_options(&Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime/host/source_read_probe.gld"),TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap()}

    #[test]
    fn borrowed_views_return_through_result_option_preserve_registers_and_exact_bytes(){
        let source=r#"fn view(data:&[u8])->Result[Option[str],int]{return Ok(Some(bytes_as_str(data)))}
fn consume(data:&[u8],a:int,b:int,c:int,d:int,e:int,f:int,g:int,text:str)->int{
let saved=view(data).unwrap_or(Option::[str]::None).unwrap_or("")
assert(len(saved)==256)
for i in 0..256 {assert(str_byte_at(saved,i)==i)}
assert(text=="preserved")
return a+b+c+d+e+f+g
}
fn main()->int{
let mut bytes:[u8;256]=[u8(0);256]
for i in 0..256 {bytes[i]=u8(i)}
assert(consume(&bytes,1,2,4,8,16,32,64,"preserved")==127)
let data:&[u8]=&bytes
assert(len(bytes_as_str(data.slice(5,5)))==0)
let tail=bytes_as_str(data.slice(253,256))
assert(len(tail)==3)
assert(str_byte_at(tail,0)==253)
assert(str_byte_at(tail,2)==255)
// All byte-string observations are over: shared freeze must end here.
bytes[0]=u8(77)
assert(bytes[0]==77)
return 0}"#;
        let tmp=Temp::new();for tier in TIERS{let art=compile(source,tier,TargetOs::LinuxX86_64).unwrap();for diagnostic in [false,true]{let path=tmp.0.join(format!("abi_{tier:?}_{diagnostic}"));exe(&golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,diagnostic).unwrap(),&path);ok(run(&mut crate::spawn::executable_command(std::path::Path::new(&(path)))));}}
    }

    #[test]
    fn source_file_bytes_and_encoding_policy_match_independent_utf8_decoder(){
        let mut cases=vec![vec![],b"fn main()->int{return 0}\n".to_vec(),"// пробелы\r\n\tключ\n".as_bytes().to_vec(),vec![b'x';262144],vec![b'x';262145],vec![0],vec![255],vec![0xc0,0x80],vec![0xed,0xa0,0x80],vec![0xf4,0x90,0x80,0x80],vec![0xe2,0x82]];cases.push(vec![0xf4,0x8f,0xbf,0xbf]);cases.push(vec![0xef,0xbb,0xbf,b'a']);
        // Independent OS boundary corpus: every singleton, scalar edges, every
        // legal width's constrained second-byte boundaries and truncated prefixes.
        for byte in 0..=255 { cases.push(vec![byte]); }
        for scalar in [0x7f,0x80,0x7ff,0x800,0xd7ff,0xe000,0xffff,0x10000,0x10ffff] {
            let mut bytes=[0;4];cases.push(char::from_u32(scalar).unwrap().encode_utf8(&mut bytes).as_bytes().to_vec());
        }
        for lead in [0xc1,0xc2,0xdf,0xe0,0xe1,0xec,0xed,0xee,0xef,0xf0,0xf1,0xf3,0xf4,0xf5] {
            for second in [0x7f,0x80,0x8f,0x90,0x9f,0xa0,0xbf,0xc0] {
                let width=if lead<0xe0 {2}else if lead<0xf0 {3}else{4};
                let mut bytes=vec![lead,second];while bytes.len()<width {bytes.push(0x80);}
                for length in 1..=bytes.len(){cases.push(bytes[..length].to_vec());}
            }
        }

        let tmp=Temp::new();let input=tmp.0.join(std::ffi::OsString::from_vec(vec![255,b' ',b'\n']));for tier in TIERS{let path=tmp.0.join(format!("read_{tier:?}"));exe(&probe(tier).bytes,&path);for data in &cases{std::fs::write(&input,data).unwrap();let r=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(&input));let error=if data.len()>262144{Some(-27)}else if std::str::from_utf8(data).is_err(){Some(-84)}else if data.contains(&0){Some(-22)}else{None};if let Some(e)=error{assert_eq!(r.status.code(),Some(1));assert_eq!(r.stdout,format!("error:{e}").as_bytes());}else{assert_eq!(r.stdout,*data);ok(r);}}
            assert_eq!(run(&mut crate::spawn::executable_command(std::path::Path::new(&(&path)))).status.code(),Some(64));let r=run(crate::spawn::executable_command(std::path::Path::new(&(path))).arg(tmp.0.join("missing")));assert_eq!(r.stdout,b"error:-2");assert_eq!(r.status.code(),Some(1));
        }
    }

    #[test]
    fn caller_capacity_exact_eof_overflow_binary_mode_and_guards(){
        let src=format!(r#"{LIB}
fn main()->int{{let mut bytes:[u8;10]=[u8(90);10]
let data:&mut[u8]=&mut bytes
let read=host_read_buffer(host_arg_at(1),data.slice(1,9))
assert(read.unwrap_or(-1)==8)
assert(data[0]==90)
assert(data[9]==90)
for i in 0..8 {{assert(i64(data[i+1])==i)}}
assert(host_read_buffer(host_arg_at(2),data.slice(1,9)).is_err())
assert(data[0]==90)
assert(data[9]==90)
assert(host_read_buffer(host_arg_at(1),data.slice(0,0)).is_err())
assert(host_read_buffer(host_arg_at(3),data.slice(0,0)).unwrap_or(-1)==0)
assert(host_source_validate(data,-1).is_err())
assert(host_source_validate(data,11).is_err())
return 0}}
"#);
        let tmp=Temp::new();let exact=tmp.0.join("exact");let overflow=tmp.0.join("overflow");let empty=tmp.0.join("empty");std::fs::write(&exact,(0..8).collect::<Vec<u8>>()).unwrap();std::fs::write(&overflow,(0..9).collect::<Vec<u8>>()).unwrap();std::fs::write(&empty,[]).unwrap();for tier in TIERS{let path=tmp.0.join(format!("capacity_{tier:?}"));build(&src,&path,tier);ok(run(crate::spawn::executable_command(std::path::Path::new(&(path))).arg(&exact).arg(&overflow).arg(&empty)));}
    }

    #[test]
    fn streaming_pipe_does_not_depend_on_stat_size(){
        let tmp=Temp::new();let data="// streamed source\n".repeat(2000).into_bytes();for tier in TIERS{let path=tmp.0.join(format!("stream_{tier:?}"));exe(&probe(tier).bytes,&path);let mut child=crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(path))).arg("/proc/self/fd/0").stdin(Stdio::piped()).stdout(Stdio::piped()), std::path::Path::new(&(path))).unwrap();{let mut input=child.stdin.take().unwrap();for part in data.chunks(79){input.write_all(part).unwrap();}}let r=child.wait_with_output().unwrap();assert_eq!(r.stdout,data);ok(r);}
    }

    #[test]
    fn repeated_success_encoding_error_overflow_and_open_error_close_descriptors(){
        let src=format!(r#"{LIB}
// Keep each temporary SRET borrow in its own frame. The bounded caller
// liveness model conservatively treats a loop's aggregate tag access as a
// use of the full reused backing; it does not prove field-level kills here.
fn readable(path:str,buffer:&mut[u8])->bool{{return host_read_source(path,buffer).is_ok()}}
fn main()->int{{
let baseline=host_open("/dev/null",0)
assert(baseline>=0)
assert(host_close(baseline)==0)
let mut bytes:[u8;8]=[u8(0);8]
for i in 0..128 {{
assert(readable(host_arg_at(1),&mut bytes))
assert(!readable(host_arg_at(2),&mut bytes))
assert(!readable(host_arg_at(3),&mut bytes))
assert(!readable(host_arg_at(4),&mut bytes))
let next=host_open("/dev/null",0)
assert(next==baseline)
assert(host_close(next)==0)
}}
return 0}}
"#);
        let tmp=Temp::new();let good=tmp.0.join("good");let invalid=tmp.0.join("invalid");let long=tmp.0.join("long");std::fs::write(&good,b"source").unwrap();std::fs::write(&invalid,[255]).unwrap();std::fs::write(&long,[b'x';9]).unwrap();for tier in TIERS{let path=tmp.0.join(format!("fds_{tier:?}"));build(&src,&path,tier);ok(run(crate::spawn::executable_command(std::path::Path::new(&(path))).arg(&good).arg(&invalid).arg(&long).arg(tmp.0.join("missing"))));}
    }
}

#[path = "support/spawn.rs"]
mod spawn;
