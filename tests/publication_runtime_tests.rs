#![forbid(unsafe_code)]
//! Temporary B0 harness for exclusive create and no-clobber artifact publication.
use golda::{ast::{OptTier,TargetOs,SirExpr,SirStmt},cpu::CpuFeatures,stdlib::StdFn};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)}
const LIB:&str=include_str!("../runtime/host/linux_publication.gld");

#[test]
fn publication_signatures_impurity_irq_and_linux_target_seal(){
    for(name,f)in[("host_create_new",StdFn::HostCreateNew),("host_rename_new",StdFn::HostRenameNew)]{assert_eq!(StdFn::resolve(Some("fs"),name),Some(f));assert!(StdFn::all_names().contains(&name));assert!(!f.is_pure());assert!(!f.requires_linux_host());assert!(f.eval_comptime(&[]).is_none());}
    for tier in TIERS {
        for expr in ["host_create_new()","host_create_new(1)","host_create_new(\"a\",0)","host_rename_new(\"a\")","host_rename_new(\"a\",0)","host_rename_new(\"a\",\"b\",0)"]{assert!(compile(&format!("fn main()->int{{return {expr}}}"),tier,TargetOs::LinuxX86_64).is_err());}
        for expr in ["host_create_new(\"a\")","host_rename_new(\"a\",\"b\")"]{
            for target in [TargetOs::WindowsX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{
                let source=format!("fn main()->int{{return {expr}}}");
                if target==TargetOs::WindowsX86_64 {compile(&source,tier,target).unwrap();}
                else {assert_eq!(compile(&source,tier,target).err().unwrap().code,"E0902");}
            }
            assert_eq!(compile(&format!("pure fn f()->int{{return {expr}}}\nfn main()->int{{return 0}}"),tier,TargetOs::LinuxX86_64).err().unwrap().code,"E0301");
            assert_eq!(compile(&format!("irq_safe fn main()->int{{return {expr}}}"),tier,TargetOs::LinuxX86_64).err().unwrap().code,"E0509");
            assert_eq!(compile(&format!("const N={expr}\nfn main()->int{{return N}}"),tier,TargetOs::LinuxX86_64).err().unwrap().code,"E0402");
        }
    }
}

#[test]
fn raw_publication_contracts_fail_closed_and_os_oracles_remain_unsupported(){
    for (f,expr) in [(StdFn::HostCreateNew,"host_create_new(\"a\")"),(StdFn::HostRenameNew,"host_rename_new(\"a\",\"b\")")] {
        let source=format!("fn main()->int{{return {expr}}}");let base=golda::frontend::SinglePassCompiler::new(&source,TargetOs::LinuxX86_64).compile_unoptimized().unwrap();golda::sir_verify::verify_program(&base).unwrap();
        for args in [vec![],vec![SirExpr::Int(0)],vec![SirExpr::Int(0),SirExpr::Int(0)]]{let mut p=base.clone();p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::StdCall{func:f,args}))];assert_eq!(golda::sir_verify::verify_program(&p).err().unwrap().code,"E0901");}
        golda::verified::VerifiedProgram::new(&base).unwrap().for_target(TargetOs::WindowsX86_64).unwrap();
        let p=golda::compile_to_sir_with_tier(&source,OptTier::O0).unwrap();assert!(matches!(golda::reference_eval::evaluate(&p,"main",&[],&mut 1000),Err(golda::reference_eval::EvalError::Unsupported)));let vm=golda::oracle_vm::PreparedProgram::new(&p).unwrap();assert!(matches!(vm.execute("main",&[],&mut 1000,&mut golda::oracle_vm::Scratch::default()),Err(golda::reference_eval::EvalError::Unsupported)));assert!(matches!(golda::memory_oracle::execute(&p,&[],Default::default()),Err(golda::memory_oracle::OracleError::Unsupported(_))));
    }
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native {
    use super::*;
    use std::{fs,io::{BufRead,BufReader,Write},os::unix::{fs::{PermissionsExt,symlink,MetadataExt},ffi::OsStringExt},path::{Path,PathBuf},process::{Child,Command,Output,Stdio},sync::{OnceLock,atomic::{AtomicU64,Ordering}},time::Duration};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("golda_publication_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));fs::create_dir_all(&p).unwrap();Self(p)}}impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn exe(bytes:&[u8],p:&Path){fs::write(p,bytes).unwrap();fs::set_permissions(p,fs::Permissions::from_mode(0o700)).unwrap();}
    fn spawn(cmd:&mut Command)->Child{
        let path = cmd.get_program().to_os_string();
        crate::spawn::try_spawn_command(cmd, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{error}"))
    }
    fn run(cmd:&mut Command)->Output{for i in 0..20{match cmd.output(){Ok(r)=>return r,Err(e)if e.raw_os_error()==Some(26)&&i<19=>std::thread::sleep(Duration::from_millis(2)),Err(e)=>panic!("{e}")}}unreachable!()}
    fn ok(r:&Output){assert_eq!(r.status.code(),Some(0),"stdout={:?} stderr={}",r.stdout,String::from_utf8_lossy(&r.stderr));}
    fn modes(art:&golda::BuildArtifact)->[Vec<u8>;2]{[art.bytes.clone(),golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,true).unwrap()]}
    fn arts(path:&Path)->Vec<[Vec<u8>;2]>{TIERS.iter().map(|&tier|modes(&golda::compile_file_with_options(path,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap())).collect()}
    fn tools()->&'static Vec<[Vec<u8>;2]>{static TOOLS:OnceLock<Vec<[Vec<u8>;2]>>=OnceLock::new();TOOLS.get_or_init(||arts(&Path::new(env!("CARGO_MANIFEST_DIR")).join("selfhost/driver/project_bundle_new.gld")))}
    fn bundle(tool:&Path,entry:&Path,stage:&Path,out:&Path)->Output{crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(tool))).arg(entry).arg(stage).arg(out).env_clear(), std::path::Path::new(&(tool)))}
    fn err(r:&Output,code:i32){assert_eq!(r.status.code(),Some(1));assert!(r.stdout.is_empty());assert_eq!(r.stderr,format!("project publication failed\n{code}\n").as_bytes());}

    #[test]
    fn exclusive_create_preserves_existing_aliases_and_publishes_private_cloexec_fd(){
        let temp=Temp::new();let original=temp.0.join("original");fs::write(&original,b"unchanged").unwrap();let hard=temp.0.join("hard");fs::hard_link(&original,&hard).unwrap();let sym=temp.0.join("symlink");symlink(&original,&sym).unwrap();let dangling=temp.0.join("dangling");symlink("not-created",&dangling).unwrap();
        let src=r#"fn create(path:str)->int{
let owner=alloc_buf(black_box(4096))
let bytes:&mut[u8]=buf_slice(owner,4096)
for i in 0..len(path){bytes[i]=u8(str_byte_at(path,i))}
let fd=host_create_new(bytes_as_str(bytes.slice(0,len(path))))
free_buf(owner)
return fd
}
fn main()->int{let fd=create(host_arg_at(1))
print_int(fd)
print("\n")
if fd>=0{assert(host_read_byte(0)==65)
assert(host_close(fd)==0)}
return 0}"#;
        for tier in TIERS{let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap();for(j,bytes)in modes(&art).iter().enumerate(){let tool=temp.0.join(format!("create{tier:?}_{j}"));exe(bytes,&tool);for path in [&original,&hard,&sym,&dangling,&temp.0]{let r=crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(path), std::path::Path::new(&(&tool)));ok(&r);assert_eq!(r.stdout,b"-17\n");}assert_eq!(fs::read(&original).unwrap(),b"unchanged");assert!(!temp.0.join("not-created").exists());
            let fresh=temp.0.join(format!("новый файл{tier:?}_{j}"));let mut child=spawn(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&fresh).stdin(Stdio::piped()).stdout(Stdio::piped()));let mut stdout=BufReader::new(child.stdout.take().unwrap());let mut line=String::new();stdout.read_line(&mut line).unwrap();let fd=line.trim().parse::<u32>().unwrap();let flags=fs::read_to_string(format!("/proc/{}/fdinfo/{fd}",child.id())).unwrap();let flags=u64::from_str_radix(flags.lines().find_map(|l|l.strip_prefix("flags:\t")).unwrap(),8).unwrap();assert_ne!(flags&0x80000,0);let m=fs::metadata(&fresh).unwrap();assert_eq!(m.len(),0);assert_eq!(m.mode()&0o177,0);child.stdin.take().unwrap().write_all(b"A").unwrap();assert_eq!(child.wait().unwrap().code(),Some(0));
        }}
    }

    #[test]
    fn no_replace_rename_keeps_collisions_byte_paths_and_legacy_rename_semantics(){
        let temp=Temp::new();let source="fn main()->int{print_int(host_rename_new(host_arg_at(1),host_arg_at(2)))\nreturn 0}";
        for tier in TIERS{let art=compile(source,tier,TargetOs::LinuxX86_64).unwrap();for(j,bytes)in modes(&art).iter().enumerate(){let tool=temp.0.join(format!("rename{tier:?}_{j}"));exe(bytes,&tool);let old=temp.0.join("old");fs::write(&old,b"source").unwrap();let target=temp.0.join("target");fs::write(&target,b"destination").unwrap();let alias=temp.0.join("alias");symlink(&target,&alias).unwrap();let same=temp.0.join("same");fs::hard_link(&old,&same).unwrap();for path in [&target,&alias,&same,&temp.0,&old]{let r=crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&old).arg(path), std::path::Path::new(&(&tool)));ok(&r);assert_eq!(r.stdout,b"-17");assert_eq!(fs::read(&old).unwrap(),b"source");}assert_eq!(fs::read(&target).unwrap(),b"destination");let long="x".repeat(5000);for (a,b) in [(std::ffi::OsStr::new(&long),old.as_os_str()),(old.as_os_str(),std::ffi::OsStr::new(&long))]{let r=crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(a).arg(b), std::path::Path::new(&(&tool)));ok(&r);assert_eq!(r.stdout,b"-36");}let fresh=temp.0.join(std::ffi::OsString::from_vec(vec![255,b' ',b'n']));let r=crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&old).arg(&fresh), std::path::Path::new(&(&tool)));ok(&r);assert_eq!(r.stdout,b"0");assert!(!old.exists());assert_eq!(fs::read(&fresh).unwrap(),b"source");for p in [&target,&alias,&same,&fresh]{fs::remove_file(p).unwrap();}}}
        let source="fn main()->int{assert(host_open(\"not-created\",2)==-22)\nassert(host_create_new(\"x\0y\")==-22)\nassert(host_rename_new(\"x\0y\",\"z\")==-22)\nassert(host_rename_new(\"x\",\"y\0z\")==-22)\nreturn host_rename(host_arg_at(1),host_arg_at(2))}";
        for tier in TIERS{let art=compile(source,tier,TargetOs::LinuxX86_64).unwrap();let tool=temp.0.join(format!("legacy{tier:?}"));exe(&art.bytes,&tool);let a=temp.0.join("a");let b=temp.0.join("b");fs::write(&a,b"new").unwrap();fs::write(&b,b"old").unwrap();ok(&crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(tool))).arg(&a).arg(&b), std::path::Path::new(&(tool))));assert_eq!(fs::read(&b).unwrap(),b"new");}
    }

    #[test]
    fn concurrent_publishers_have_exactly_one_winner_and_do_not_clobber(){
        let temp=Temp::new();let source="fn main()->int{println(\"ready\")\nassert(host_read_byte(0)==65)\nprint_int(host_rename_new(host_arg_at(1),host_arg_at(2)))\nreturn 0}";
        for tier in TIERS{let art=compile(source,tier,TargetOs::LinuxX86_64).unwrap();for(j,bytes)in modes(&art).iter().enumerate(){let tool=temp.0.join(format!("race{tier:?}_{j}"));exe(bytes,&tool);let target=temp.0.join(format!("winner{tier:?}_{j}"));let mut children=Vec::new();for i in 0..8{let old=temp.0.join(format!("candidate{i}"));fs::write(&old,format!("payload {i}")).unwrap();let mut child=spawn(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&old).arg(&target).stdin(Stdio::piped()).stdout(Stdio::piped()));let mut output=BufReader::new(child.stdout.take().unwrap());let mut line=String::new();output.read_line(&mut line).unwrap();assert_eq!(line,"ready\n");children.push((i,old,child,output));}for(_,_,child,_)in &mut children{child.stdin.take().unwrap().write_all(b"A").unwrap();}let mut winners=Vec::new();for(i,old,mut child,mut output)in children{let mut result=String::new();std::io::Read::read_to_string(&mut output,&mut result).unwrap();assert_eq!(child.wait().unwrap().code(),Some(0));if result=="0"{winners.push(i);assert!(!old.exists());}else{assert_eq!(result,"-17");assert_eq!(fs::read_to_string(&old).unwrap(),format!("payload {i}"));fs::remove_file(old).unwrap();}}assert_eq!(winners.len(),1);assert_eq!(fs::read_to_string(target).unwrap(),format!("payload {}",winners[0]));}}
    }

    #[test]
    fn project_publication_grows_then_commits_once_without_touching_sources(){
        let temp=Temp::new();let entry=temp.0.join("проект.gld");let stage=temp.0.join("временный файл");let destination=temp.0.join("результат.gld");let mut imports=String::new();let mut expected=String::new();for i in 0..70{let body=format!("//{}\nfn v{i}()->int{{return {i}}}\n","x".repeat(4000));fs::write(temp.0.join(format!("{i}.gld")),&body).unwrap();imports+=&format!("import \"{i}.gld\"\n");expected+=&body;expected+="\n";}let root=format!("{imports}fn main()->int{{return v69()-69}}\n");fs::write(&entry,&root).unwrap();expected+=&"\n\n".repeat(70);expected+="fn main()->int{return v69()-69}\n\n";
        for(i,pair)in tools().iter().enumerate(){for(j,bytes)in pair.iter().enumerate(){let tool=temp.0.join(format!("bundle{i}_{j}"));exe(bytes,&tool);let out=bundle(&tool,&entry,&stage,&destination);ok(&out);assert!(out.stdout.is_empty()&&out.stderr.is_empty());assert_eq!(fs::read(&destination).unwrap(),expected.as_bytes());assert!(!stage.exists());err(&bundle(&tool,&entry,&stage,&destination),-17);assert!(!stage.exists());err(&bundle(&tool,&entry,&stage,&entry),-17);assert_eq!(fs::read_to_string(&entry).unwrap(),root);assert!(!stage.exists());err(&bundle(&tool,&entry,&entry,&stage),-17);assert_eq!(fs::read_to_string(&entry).unwrap(),root);err(&bundle(&tool,&stage,&stage,&destination),-2);assert!(!stage.exists());let missing_dep=temp.0.join("missing-dependency.gld");fs::write(&missing_dep,"import \"временный файл\"\n").unwrap();err(&bundle(&tool,&missing_dep,&stage,&destination),-2);assert!(!stage.exists());err(&bundle(&tool,&entry,&stage,&temp.0.join("absent/out")),-2);assert!(!stage.exists());assert_eq!(fs::read(&destination).unwrap(),expected.as_bytes());assert_eq!(crate::spawn::output_command(&mut crate::spawn::executable_command(std::path::Path::new(&(&tool))), std::path::Path::new(&(&tool))).status.code(),Some(64));fs::remove_file(&destination).unwrap();}}
    }

    #[test]
    fn emission_rename_and_cleanup_failures_do_not_masquerade_as_success(){
        let temp=Temp::new();let entry=temp.0.join("entry.gld");fs::write(&entry,"// complete artifact\n").unwrap();let stage=temp.0.join("stage");let output=temp.0.join("output");
        fn patch(bytes:&mut[u8],needle:&[u8]){let found:Vec<_>=bytes.windows(needle.len()).enumerate().filter_map(|(i,w)|(w==needle).then_some(i)).collect();assert_eq!(found.len(),1);bytes[found[0]+1..found[0]+5].copy_from_slice(&999999u32.to_le_bytes());}
        for(i,pair)in tools().iter().enumerate(){for(j,bytes)in pair.iter().enumerate(){
            let tool=temp.0.join(format!("write{i}_{j}"));exe(bytes,&tool);let report=temp.0.join("write-fault.json");let failed=run(Command::new("python3").arg("tests/support/linux_stage_write_fault.py").arg(&report).arg(&tool).arg(&entry).arg(&stage).arg(&output));err(&failed,-38);assert!(fs::read_to_string(&report).unwrap().contains("\"injected\": 1"));assert!(!stage.exists()&&!output.exists());
            let mut failed_rename=bytes.clone();patch(&mut failed_rename,&[0xb8,0x3c,1,0,0,0x0f,0x05]);exe(&failed_rename,&tool);err(&bundle(&tool,&entry,&stage,&output),-38);assert!(!stage.exists()&&!output.exists());
            fs::write(&output,b"preserve").unwrap();let mut failed_cleanup=bytes.clone();patch(&mut failed_cleanup,&[0xb8,7,1,0,0,0x0f,0x05]);exe(&failed_cleanup,&tool);let r=bundle(&tool,&entry,&stage,&output);assert_eq!(r.status.code(),Some(1));assert!(r.stdout.is_empty());assert_eq!(r.stderr,b"project publication failed\n-17\nproject stage cleanup failed\n-38\n");assert_eq!(fs::read(&output).unwrap(),b"preserve");assert_eq!(fs::read(&stage).unwrap(),b"// complete artifact\n\n");fs::remove_file(&stage).unwrap();fs::remove_file(&output).unwrap();
        }}
        let source=format!("{LIB}\nfn main()->int{{let result=host_publication_finish(host_arg_at(1),host_arg_at(2),-1,0)\nassert(result.status==-9 and result.cleanup==0)\nreturn 0}}");for tier in TIERS{fs::write(&stage,b"owned stage").unwrap();let art=compile(&source,tier,TargetOs::LinuxX86_64).unwrap();let tool=temp.0.join(format!("close{tier:?}"));exe(&art.bytes,&tool);ok(&crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(tool))).arg(&stage).arg(&output), std::path::Path::new(&(tool))));assert!(!stage.exists()&&!output.exists());}
    }

    #[test]
    fn repeated_publication_releases_every_mapping_and_fd_before_return(){
        let temp=Temp::new();let entry=temp.0.join("entry.gld");fs::write(&entry,format!("//{}\n","x".repeat(200000))).unwrap();let stage=temp.0.join("stage");let output=temp.0.join("output");let wrapper=temp.0.join("wrapper.gld");fs::write(&wrapper,format!(r#"import "{}/selfhost/driver/project_publication.gld"
fn main()->int{{
let initial:[int;4]=[1,1,1024,1]
let limits:[int;4]=[128,65536,524288,8192]
println("ready")
assert(host_read_byte(0)==65)
for round in 0..32{{
let published=project_publish_bundle(host_arg_at(1),host_arg_at(2),host_arg_at(3),&initial,&limits)
assert(published.status==0 and published.cleanup==0)
let collision=project_publish_bundle(host_arg_at(1),host_arg_at(2),host_arg_at(3),&initial,&limits)
assert(collision.status==-17 and collision.cleanup==0)
assert(host_remove(host_arg_at(3),0)==0)
let missing=project_publish_bundle(host_arg_at(2),host_arg_at(2),host_arg_at(3),&initial,&limits)
assert(missing.status==-2 and missing.cleanup==0)
}}
println("done")
assert(host_read_byte(0)==66)
return 0}}
"#,env!("CARGO_MANIFEST_DIR"))).unwrap();
        fn resources(pid:u32)->(u64,usize){let mapped=fs::read_to_string(format!("/proc/{pid}/maps")).unwrap().lines().map(|line|{let(a,b)=line.split_whitespace().next().unwrap().split_once('-').unwrap();u64::from_str_radix(b,16).unwrap()-u64::from_str_radix(a,16).unwrap()}).sum();(mapped,fs::read_dir(format!("/proc/{pid}/fd")).unwrap().count())}
        for(i,pair)in arts(&wrapper).iter().enumerate(){for(j,bytes)in pair.iter().enumerate(){let tool=temp.0.join(format!("cleanup{i}_{j}"));exe(bytes,&tool);let mut child=spawn(crate::spawn::executable_command(std::path::Path::new(&(tool))).arg(&entry).arg(&stage).arg(&output).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()));let mut stdout=BufReader::new(child.stdout.take().unwrap());let mut line=String::new();stdout.read_line(&mut line).unwrap();assert_eq!(line,"ready\n");let before=resources(child.id());child.stdin.as_mut().unwrap().write_all(b"A").unwrap();line.clear();stdout.read_line(&mut line).unwrap();assert_eq!(line,"done\n");let after=resources(child.id());child.stdin.take().unwrap().write_all(b"B").unwrap();ok(&child.wait_with_output().unwrap());assert_eq!(before,after);assert!(!stage.exists()&&!output.exists());}}
    }
}

#[path = "support/spawn.rs"]
mod spawn;
