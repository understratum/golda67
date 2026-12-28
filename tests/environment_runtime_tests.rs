#![forbid(unsafe_code)]
//! Temporary B0 harness. Controlled OS envp, including a tiny independent execve
//! launcher for duplicate/malformed raw entries unavailable through Command.env.
use golda::{ast::{OptTier,TargetOs,SirExpr,SirStmt,Type},cpu::CpuFeatures,stdlib::StdFn};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)}
const LIB:&str=include_str!("../runtime/host/linux_environment.gld");

#[test]
fn environment_signatures_purity_ctfe_and_target_seals(){
    for(name,f)in[("host_env_count",StdFn::HostEnvCount),("host_env_at",StdFn::HostEnvAt)]{assert_eq!(StdFn::resolve(Some("process"),name),Some(f));assert!(StdFn::all_names().contains(&name));assert!(!f.is_pure());assert!(!f.requires_linux_host());assert!(f.eval_comptime(&[]).is_none());}
    for expr in ["host_env_count(1)","host_env_at()","host_env_at(true)","host_env_at(\"x\")"]{assert!(compile(&format!("fn main()->int {{let x={expr}\nreturn 0}}"),OptTier::O0,TargetOs::LinuxX86_64).is_err());}
    assert_eq!(compile("const N=host_env_count()\nfn main()->int{return N}",OptTier::O0,TargetOs::LinuxX86_64).err().unwrap().code,"E0402");
    for expr in ["host_env_count()","len(host_env_at(0))"]{for tier in TIERS{for target in [TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{assert_eq!(compile(&format!("fn main()->int {{return {expr}}}"),tier,target).err().unwrap().code,"E0902");}}}
}

#[test]
fn raw_environment_values_cannot_be_laundered_into_writable_storage(){
    let base=golda::compile_to_sir_with_tier("fn main()->int{return host_env_count()}",OptTier::O0).unwrap();
    let mut p=base.clone();p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::StdCall{func:StdFn::HostEnvAt,args:vec![]}))];assert!(golda::sir_verify::verify_program(&p).is_err());
    let mut p=base.clone();p.funcs[0].ret_ty=Type::Slice{elem:Box::new(Type::BitInt{signed:false,bits:8}),mutable:true};p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::StdCall{func:StdFn::HostEnvAt,args:vec![SirExpr::Int(0)]}))];assert!(golda::sir_verify::verify_program(&p).is_err());
    for tier in TIERS{let src="fn main()->int {let raw=host_env_at(0)\nlet ptr=fat_ptr_raw_ptr(raw)\nlet data: &mut [u8]=fat_ptr_make(ptr,len(raw))\ndata[0]=u8(65)\nreturn 0}";assert!(compile(src,tier,TargetOs::LinuxX86_64).is_err(),"readonly environment became mutable");}
    golda::verified::VerifiedProgram::new(&base).unwrap().for_target(TargetOs::WindowsX86_64).unwrap();
}

#[test]
fn environment_os_oracles_explicitly_refuse_to_invent_values(){
    for expr in ["host_env_count()","len(host_env_at(0))"]{let p=golda::compile_to_sir_with_tier(&format!("fn main()->int {{return {expr}}}"),OptTier::O0).unwrap();assert!(matches!(golda::reference_eval::evaluate(&p,"main",&[],&mut 1000),Err(golda::reference_eval::EvalError::Unsupported)));let vm=golda::oracle_vm::PreparedProgram::new(&p).unwrap();assert!(matches!(vm.execute("main",&[],&mut 1000,&mut golda::oracle_vm::Scratch::default()),Err(golda::reference_eval::EvalError::Unsupported)));assert!(matches!(golda::memory_oracle::execute(&p,&[],Default::default()),Err(golda::memory_oracle::OracleError::Unsupported(_))));}
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native{
    use super::*;
    use std::{path::{Path,PathBuf},process::{Command,Output},os::unix::{fs::PermissionsExt,ffi::OsStringExt,ffi::OsStrExt},sync::atomic::{AtomicU64,Ordering},collections::BTreeSet};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("golda_environment_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir_all(&p).unwrap();Self(p)}}impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    fn exe(bytes:&[u8],path:&Path){std::fs::write(path,bytes).unwrap();std::fs::set_permissions(path,std::fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(cmd:&mut Command)->Output{
        let path = cmd.get_program().to_os_string();
        crate::spawn::try_output_command(cmd, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{error}"))
    }
    fn ok(r:Output){assert_eq!(r.status.code(),Some(0),"stdout={:?}, stderr={:?}",r.stdout,r.stderr);}
    fn build(src:&str,path:&Path,tier:OptTier){exe(&compile(src,tier,TargetOs::LinuxX86_64).unwrap().bytes,path);}
    fn driver(tier:OptTier)->golda::BuildArtifact{golda::compile_file_with_options(&Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime/host/environment_probe.gld"),TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap()}

    #[test]
    fn entry_stack_bounds_empty_environment_and_raw_enumeration(){
        let source="fn main()->int {let count=host_env_count()\nprint_int(count)\nassert(len(host_env_at(-1))==0)\nassert(len(host_env_at(count))==0)\nassert(len(host_env_at(9223372036854775807))==0)\nfor i in 0..count {print(\"|\")\nprint(host_env_at(i))}\nreturn 0}";
        let tmp=Temp::new();for tier in TIERS{let art=compile(source,tier,TargetOs::LinuxX86_64).unwrap();for diagnostic in [false,true]{let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,diagnostic).unwrap();let path=tmp.0.join(format!("raw_{tier:?}_{diagnostic}"));exe(&bytes,&path);let r=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).env_clear());assert_eq!(r.stdout,b"0");ok(r);
            let r=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).env_clear().env("A","one=two").env("B","").env("C","spaces here").arg("").arg("extra argv"));let mut parts=r.stdout.split(|b|*b==b'|');assert_eq!(parts.next(),Some(b"3".as_slice()));assert_eq!(parts.map(|b|b.to_vec()).collect::<BTreeSet<_>>(),BTreeSet::from([b"A=one=two".to_vec(),b"B=".to_vec(),b"C=spaces here".to_vec()]));ok(r);
        }}
    }

    #[test]
    fn lookup_distinguishes_absent_empty_binary_case_and_large_values(){
        let tmp=Temp::new();for tier in TIERS{let path=tmp.0.join(format!("lookup_{tier:?}"));exe(&driver(tier).bytes,&path);
            for(key,value)in[(b"A".to_vec(),vec![]),(b"A".to_vec(),b"space = value\n".to_vec()),(vec![255,b'K'],vec![254,253,b'=',b' ']),("ключ".as_bytes().to_vec(),"значение".as_bytes().to_vec()),(b"LONG".to_vec(),vec![b'x';70000])]{let r=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).env_clear().env(std::ffi::OsString::from_vec(key.clone()),std::ffi::OsString::from_vec(value.clone())).arg(std::ffi::OsString::from_vec(key)));assert_eq!(r.stdout,[b"present:".as_slice(),&value].concat());ok(r);}
            let r=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).env_clear().env("CASE","one").env("CASE_EXTRA","two").arg("case"));assert_eq!(r.stdout,b"missing");ok(r);
            let r=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).env_clear().arg("MISSING"));assert_eq!(r.stdout,b"missing");ok(r);
            for invalid in ["","A=B"]{let r=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).env_clear().arg(invalid));assert_eq!(r.status.code(),Some(1));assert_eq!(r.stdout,b"error:-22");}
            assert_eq!(run(crate::spawn::executable_command(std::path::Path::new(&(&path))).env_clear()).status.code(),Some(64));
        }
    }

    // Independent minimal ELF execve launcher: one RX PT_LOAD, fixed Linux
    // instructions, argv/envp built as test data. No Golda helper decides the
    // raw envp content; Command.env cannot represent duplicates or no-equals.
    fn launch_image(target:&Path,key:&[u8],environment:&[Vec<u8>])->Vec<u8>{
        const BASE:u64=0x400000;
        fn string(out:&mut Vec<u8>,s:&[u8])->u64{assert!(!s.contains(&0));let p=BASE+out.len()as u64;out.extend_from_slice(s);out.push(0);p}
        fn table(out:&mut Vec<u8>,values:&[u64])->u64{while out.len()%8!=0{out.push(0);}let p=BASE+out.len()as u64;for v in values.iter().copied().chain([0]){out.extend_from_slice(&v.to_le_bytes());}p}
        let mut out=vec![0;256];out.extend_from_slice(&[0x48,0xbf]);out.extend_from_slice(&[0;8]);out.extend_from_slice(&[0x48,0xbe]);out.extend_from_slice(&[0;8]);out.extend_from_slice(&[0x48,0xba]);out.extend_from_slice(&[0;8]);out.extend_from_slice(&[0xb8,59,0,0,0,0x0f,0x05,0xbf,111,0,0,0,0xb8,231,0,0,0,0x0f,0x05,0x0f,0x0b]);
        let path=string(&mut out,target.as_os_str().as_bytes());let key=string(&mut out,key);let args=table(&mut out,&[path,key]);let entries:Vec<_>=environment.iter().map(|v|string(&mut out,v)).collect();let env=table(&mut out,&entries);
        for(at,value)in[(258,path),(268,args),(278,env)]{out[at..at+8].copy_from_slice(&value.to_le_bytes());}
        out[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");for(at,value)in[(16,2u16),(18,62),(52,64),(54,56),(56,1)]{out[at..at+2].copy_from_slice(&value.to_le_bytes());}out[20..24].copy_from_slice(&1u32.to_le_bytes());out[64..68].copy_from_slice(&1u32.to_le_bytes());out[68..72].copy_from_slice(&5u32.to_le_bytes());let length=out.len()as u64;for(at,value)in[(24,BASE+256),(32,64),(80,BASE),(88,BASE),(96,length),(104,length),(112,4096)]{out[at..at+8].copy_from_slice(&value.to_le_bytes());}out
    }

    #[test]
    fn raw_duplicate_malformed_and_empty_entries_have_explicit_lookup_policy(){
        let tmp=Temp::new();let raw=vec![b"DUP=first".to_vec(),b"BROKEN".to_vec(),vec![],b"DUP=second".to_vec(),b"EMPTY=".to_vec(),b"=ignored".to_vec(),b"DUP_EXTRA=no".to_vec(),b"K=a=b".to_vec()];
        for tier in TIERS{let target=tmp.0.join(format!("target_{tier:?}"));exe(&driver(tier).bytes,&target);for(key,expected)in[("DUP",b"present:first".as_slice()),("EMPTY",b"present:"),("BROKEN",b"missing"),("K",b"present:a=b"),("MISSING",b"missing")]{let launcher=tmp.0.join(format!("launcher_{tier:?}_{key}"));exe(&launch_image(&target,key.as_bytes(),&raw),&launcher);let r=run(&mut crate::spawn::executable_command(std::path::Path::new(&(launcher))));assert_eq!(r.stdout,expected);ok(r);}
            let count_target=tmp.0.join(format!("count_{tier:?}"));build("fn main()->int {assert(host_env_count()==8)\nassert(len(host_env_at(2))==0)\nassert(host_env_at(3)==\"DUP=second\")\nassert(len(host_env_at(8))==0)\nreturn 0}",&count_target,tier);let launcher=tmp.0.join(format!("count_launcher_{tier:?}"));exe(&launch_image(&count_target,b"unused",&raw),&launcher);ok(run(&mut crate::spawn::executable_command(std::path::Path::new(&(launcher)))));
        }
    }

    #[test]
    fn inherited_views_survive_returns_option_result_and_register_pressure(){
        let source=format!(r#"{LIB}
fn inherited(index:int)->str{{return host_env_at(index)}}
fn lookup(key:str)->Option[str]{{return host_env_lookup(key).unwrap_or(Option::[str]::None)}}
fn consume(key:str,a:int,b:int,c:int,d:int,e:int,f:int,g:int,text:str)->int{{
let snapshot=inherited(0)
let saved=len(snapshot)
assert(host_env_count()==2)
let other=inherited(1)
assert(len(other)>0)
let value=lookup(key).unwrap_or("missing")
assert(value=="payload")
assert(len(snapshot)==saved)
assert(snapshot==inherited(0))
assert(text=="preserved")
return a+b+c+d+e+f+g
}}
fn main()->int{{let key="XNAMEY"
assert(consume(key.slice(1,5),1,2,4,8,16,32,64,"preserved")==127)
return 0}}
"#);
        let tmp=Temp::new();for tier in TIERS{let art=compile(&source,tier,TargetOs::LinuxX86_64).unwrap();for diagnostic in [false,true]{let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,diagnostic).unwrap();let path=tmp.0.join(format!("views_{tier:?}_{diagnostic}"));exe(&bytes,&path);ok(run(crate::spawn::executable_command(std::path::Path::new(&(path))).env_clear().env("NAME","payload").env("OTHER","different length entry")));}}
    }

    #[test]
    fn child_environment_remains_empty_and_parent_snapshot_is_not_modified(){
        let tmp=Temp::new();let child=tmp.0.join("child");build(&format!("{LIB}\nfn main()->int {{assert(host_env_count()==0)\nassert(host_env_lookup(\"GOLDA_ENV_SENTINEL\").unwrap_or(Option::[str]::None).is_none())\nprint(\"child clean\")\nreturn 0}}"),&child,OptTier::O0);
        let source=format!("{LIB}\nfn main()->int {{let before=host_env_lookup(\"GOLDA_ENV_SENTINEL\").unwrap_or(Option::[str]::None).unwrap_or(\"missing\")\nassert(before==\"parent only\")\nlet argv:[u8;1]=[u8(0);1]\nassert(host_run(host_arg_at(1),&argv,0,1,2)==0)\nassert(host_env_count()==1)\nassert(before==\"parent only\")\nreturn 0}}");
        for tier in TIERS{let path=tmp.0.join(format!("parent_{tier:?}"));build(&source,&path,tier);let r=run(crate::spawn::executable_command(std::path::Path::new(&(path))).env_clear().env("GOLDA_ENV_SENTINEL","parent only").arg(&child));assert_eq!(r.stdout,b"child clean");ok(r);}
    }
}

#[path = "support/spawn.rs"]
mod spawn;
