#![forbid(unsafe_code)]
//! Temporary B0 harness for the native Golda allocate/free/reload driver.
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};
use std::path::Path;
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile_file(path:&Path,tier:OptTier)->golda::BuildArtifact{golda::compile_file_with_options(path,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap()}

#[test]
fn heap_views_do_not_survive_free_or_gain_write_authority(){
    for tier in TIERS {
        let valid="fn main()->int{let b=alloc_buf(black_box(8))\nlet v:&mut[u8]=buf_slice(b,8)\nv[0]=u8(65)\nassert(host_write(-1,v,0,1)==-9)\nfree_buf(b)\nreturn 0}";
        golda::compile_source_with_options(valid,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();
        for bad in [
            "fn main()->int{let b=alloc_buf(black_box(8))\nlet v:&[u8]=buf_slice(b,8)\nfree_buf(b)\nreturn host_write(1,v,0,1)}",
            "fn main()->int{let b=alloc_buf(black_box(8))\nlet v:&[u8]=buf_slice(b,8)\nfree_buf(b)\nlet next=alloc_buf(black_box(8))\nlet status=host_write(1,v,0,1)\nfree_buf(next)\nreturn status}",
            "fn main()->int{let b=alloc_buf(black_box(8))\nlet v:&[u8]=buf_slice(b,8)\nv[0]=u8(65)\nfree_buf(b)\nreturn 0}",
        ] {assert!(golda::compile_source_with_options(bad,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).is_err(),"accepted stale/readonly view at {tier:?}");}
        let path=Path::new(env!("CARGO_MANIFEST_DIR")).join("selfhost/driver/project_bundle_heap.gld");
        for target in [TargetOs::WindowsX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{let error=golda::compile_file_with_options(&path,target,CpuFeatures::baseline(),tier,None).err().unwrap();assert!(error.contains("E0902"),"{error}");}
    }
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native {
    use super::*;
    use std::{fs,io::{BufRead,BufReader,Write},os::unix::{fs::{PermissionsExt,symlink},ffi::OsStringExt},path::PathBuf,process::{Command,Output,Stdio},sync::{OnceLock,atomic::{AtomicU64,Ordering}}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("golda_heap_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));fs::create_dir_all(&p).unwrap();Self(p)}}impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn exe(bytes:&[u8],p:&Path){fs::write(p,bytes).unwrap();fs::set_permissions(p,fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(cmd:&mut Command)->Output{
        let path = cmd.get_program().to_os_string();
        crate::spawn::try_output_command(cmd, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{error}"))
    }
    fn ok(r:&Output){assert_eq!(r.status.code(),Some(0),"stderr={}",String::from_utf8_lossy(&r.stderr));}
    struct Tool{normal:Vec<u8>,diagnostic:Vec<u8>}
    fn artifacts(path:&Path)->Vec<Tool>{TIERS.iter().map(|&tier|{let art=compile_file(path,tier);let diagnostic=golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,true).unwrap();Tool{normal:art.bytes,diagnostic}}).collect()}
    fn tools()->&'static Vec<Tool>{static TOOLS:OnceLock<Vec<Tool>>=OnceLock::new();TOOLS.get_or_init(||artifacts(&Path::new(env!("CARGO_MANIFEST_DIR")).join("selfhost/driver/project_bundle_heap.gld")))}
    fn wrapper(temp:&Temp,main:&str)->Vec<Tool>{let path=temp.0.join("wrapper.gld");fs::write(&path,format!("import \"{}/selfhost/driver/project_heap.gld\"\nimport \"{}/selfhost/driver/project_diagnostic.gld\"\nfn project_test_status(entry:str,fd:int,initial:&[int],limits:&[int])->int{{match project_bundle_heap(entry,fd,initial,limits){{Err(error)=>{{return error}},Ok(written)=>{{return 0}},}}}}\n{main}",env!("CARGO_MANIFEST_DIR"),env!("CARGO_MANIFEST_DIR"))).unwrap();artifacts(&path)}
    fn bundle(tool:&Path,input:&Path)->Output{run(crate::spawn::executable_command(std::path::Path::new(&(tool))).arg(input).env_clear())}
    fn error(r:&Output,code:i32){assert_eq!(r.status.code(),Some(1));assert!(r.stdout.is_empty(),"failed graph published bytes");assert!(r.stderr.ends_with(format!("{code}\n").as_bytes()),"{}",String::from_utf8_lossy(&r.stderr));}

    #[test]
    fn graph_and_source_grow_past_old_cli_limits_with_independent_output(){
        let temp=Temp::new();let input=temp.0.join("root.gld");let mut imports=String::new();let mut expected=String::new();
        for i in 0..70 {let body=format!("// module {i}: {}\nfn leaf{i}()->int{{return {i}}}\n","x".repeat(4000));fs::write(temp.0.join(format!("leaf{i}.gld")),&body).unwrap();imports+=&format!("import \"leaf{i}.gld\"\n");expected+=&body;expected+="\n";}
        let late=temp.0.join("late.gld");fs::write(&late,format!("{imports}import \"missing.gld\"\n")).unwrap();
        let main="fn main()->int{return leaf69()-69}\n";fs::write(&input,format!("{imports}{main}")).unwrap();expected+=&"\n\n".repeat(70);expected+=main;expected+="\n";assert!(expected.len()>262144);
        for (i,tool) in tools().iter().enumerate(){for bytes in [&tool.normal,&tool.diagnostic]{let path=temp.0.join(format!("heap{i}"));exe(bytes,&path);let out=bundle(&path,&input);ok(&out);assert_eq!(out.stdout,expected.as_bytes());assert_eq!(bundle(&path,&input).stdout,out.stdout);error(&bundle(&path,&late),-2);let art=golda::compile_source_with_options(&expected,TargetOs::LinuxX86_64,CpuFeatures::baseline(),TIERS[i],None).unwrap();let result=temp.0.join(format!("result{i}"));exe(&art.bytes,&result);ok(&run(&mut crate::spawn::executable_command(std::path::Path::new(&(result)))));}}
    }

    #[test]
    fn aggregate_path_cache_grows_with_utf8_aliases_and_cycles(){
        let temp=Temp::new();let dir=temp.0.join("проект с пробелами");fs::create_dir(&dir).unwrap();let prefix="x".repeat(140);let leaf="// leaf\n";let mut imports=String::new();let mut expected=String::new();
        for i in 0..400 {let name=format!("{prefix}{i}.gld");fs::write(dir.join(&name),leaf).unwrap();imports+=&format!("import \"{name}\"\n");expected+=leaf;expected+="\n";}
        let input=dir.join(std::ffi::OsString::from_vec(vec![255,b' ',b'r']));fs::write(&input,format!("{imports}// root\n")).unwrap();expected+=&"\n\n".repeat(400);expected+="// root\n\n";
        // Aliases to the same inode are not additional nodes, including a cycle.
        let cycle=dir.join("cycle.gld");fs::write(&cycle,"import \"alias.gld\"\n// cycle\n").unwrap();symlink("cycle.gld",dir.join("alias.gld")).unwrap();
        for (i,tool) in tools().iter().enumerate(){let path=temp.0.join(format!("paths{i}"));exe(&tool.normal,&path);let out=bundle(&path,&input);ok(&out);assert_eq!(out.stdout,expected.as_bytes());let out=bundle(&path,&cycle);ok(&out);assert_eq!(out.stdout,b"\n\n// cycle\n\n");}
    }

    #[test]
    fn inclusive_configured_limits_fail_without_partial_graph_output(){
        let temp=Temp::new();let matrix=wrapper(&temp,r#"
fn main()->int{
let initial:[int;4]=[1,1,1,1]
let mut limits:[int;4]=[4,4096,256,4096]
if host_arg_at(2)=="path"{limits[1]=1}
if host_arg_at(2)=="scratch"{limits[3]=1}
if host_arg_at(2)=="invalid"{limits[0]=0}
if host_arg_at(2)=="huge"{limits[0]=4097}
if host_arg_at(2)=="ceiling"{limits[0]=4096
limits[1]=1048576
limits[2]=16777216
limits[3]=65536}
match project_bundle_heap(host_arg_at(1),1,&initial,&limits){
Err(error)=>{project_error_number(error)
return 1},
Ok(written)=>{return 0},
}}
"#);
        let input=temp.0.join("bytes.gld");let nodes=temp.0.join("nodes.gld");let fit=temp.0.join("fit.gld");let mut imports=String::new();for i in 0..4{fs::write(temp.0.join(format!("{i}.gld")),"// leaf").unwrap();imports+=&format!("import \"{i}.gld\"\n");if i==2{fs::write(&fit,&imports).unwrap();}}fs::write(&nodes,imports).unwrap();
        for (i,tool) in matrix.iter().enumerate(){for bytes in [&tool.normal,&tool.diagnostic]{let path=temp.0.join(format!("limits{i}"));exe(bytes,&path);fs::write(&input,format!("//{}","x".repeat(254))).unwrap();let out=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(&input).arg("source"));ok(&out);assert_eq!(out.stdout.len(),257);fs::write(&input,format!("//{}","x".repeat(255))).unwrap();error(&run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(&input).arg("source")),-27);ok(&run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(&fit).arg("nodes")));error(&run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(&nodes).arg("nodes")),-7);
            for (mode,code) in [("path",-36),("scratch",-36),("invalid",-22),("huge",-22)]{error(&run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(&input).arg(mode)),code);}
            // Full hard ceilings are accepted policy, not allocated eagerly.
            ok(&run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(&input).arg("ceiling")));
        }}
    }

    #[test]
    fn noncapacity_errors_and_output_failures_are_terminal(){
        let temp=Temp::new();let missing=temp.0.join("missing");let invalid=temp.0.join("invalid");let nul=temp.0.join("nul");let bare=temp.0.join("bare");let long=temp.0.join("long");let source=temp.0.join("source");fs::write(&invalid,[255]).unwrap();fs::write(&nul,b"//\0").unwrap();fs::write(&bare,"import bare").unwrap();fs::write(&long,format!("import \"{}\"","x".repeat(5000))).unwrap();fs::write(&source,"// output\n").unwrap();
        for(i,tool)in tools().iter().enumerate(){for bytes in [&tool.normal,&tool.diagnostic]{let path=temp.0.join(format!("error{i}"));exe(bytes,&path);for (entry,code) in [(&missing,-2),(&invalid,-84),(&nul,-22),(&bare,-95),(&long,-36),(&temp.0,-22)]{error(&bundle(&path,entry),code);}assert_eq!(run(&mut crate::spawn::executable_command(std::path::Path::new(&(&path)))).status.code(),Some(64));let full=fs::OpenOptions::new().write(true).open("/dev/full").unwrap();let out=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(&source).stdout(Stdio::from(full)));error(&out,-28);}}
        // Scalar attempt protocol keeps emission failures out of reload paths.
        let matrix=wrapper(&temp,r#"fn main()->int{
let initial:[int;4]=[1,1,1,1]
let limits:[int;4]=[8,4096,4096,4096]
assert(project_test_status(host_arg_at(1),-1,&initial,&limits)==-9)
return 0
}"#);for(i,tool)in matrix.iter().enumerate(){let path=temp.0.join(format!("badfd{i}"));exe(&tool.normal,&path);ok(&bundle(&path,&source));}
    }

    #[test]
    fn repeated_success_and_failures_return_all_mappings_and_fds_to_os(){
        let temp=Temp::new();let input=temp.0.join("large.gld");fs::write(&input,format!("//{}\n","x".repeat(200000))).unwrap();fs::write(temp.0.join("invalid"),[255]).unwrap();
        let matrix=wrapper(&temp,r#"
fn main()->int{
let fd=host_open("/dev/null",1)
assert(fd>=0)
let initial:[int;4]=[1,1,1024,1]
let limits:[int;4]=[128,65536,524288,8192]
let tiny:[int;4]=[1,1,1,1]
let limited:[int;4]=[128,65536,1024,8192]
println("ready")
assert(host_read_byte(0)==65)
for round in 0..32{
assert(project_bundle_heap(host_arg_at(1),fd,&initial,&limits).unwrap_or(-1)==0)
assert(project_test_status(host_arg_at(2),fd,&initial,&limits)==-2)
assert(project_test_status(host_arg_at(3),fd,&initial,&limits)==-84)
assert(project_test_status(host_arg_at(1),fd,&tiny,&tiny)==-36)
assert(project_test_status(host_arg_at(1),fd,&initial,&limited)==-27)
assert(project_test_status(host_arg_at(1),-1,&initial,&limits)==-9)
}
println("done")
assert(host_read_byte(0)==66)
host_close(fd)
return 0
}"#);
        fn resources(pid:u32)->(u64,usize){let maps=fs::read_to_string(format!("/proc/{pid}/maps")).unwrap().lines().map(|line|{let range=line.split_whitespace().next().unwrap();let(a,b)=range.split_once('-').unwrap();u64::from_str_radix(b,16).unwrap()-u64::from_str_radix(a,16).unwrap()}).sum();(maps,fs::read_dir(format!("/proc/{pid}/fd")).unwrap().count())}
        for(i,tool)in matrix.iter().enumerate(){for (j,bytes) in [&tool.normal,&tool.diagnostic].iter().enumerate(){let path=temp.0.join(format!("cleanup{i}_{j}"));exe(bytes,&path);let mut child=crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(&input).arg(temp.0.join("missing")).arg(temp.0.join("invalid")).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()), std::path::Path::new(&(&path))).unwrap();let mut output=BufReader::new(child.stdout.take().unwrap());let mut control=child.stdin.take().unwrap();let mut line=String::new();output.read_line(&mut line).unwrap();assert_eq!(line,"ready\n");let before=resources(child.id());control.write_all(b"A").unwrap();line.clear();output.read_line(&mut line).unwrap();assert_eq!(line,"done\n");let after=resources(child.id());control.write_all(b"B").unwrap();let result=child.wait_with_output().unwrap();ok(&result);assert_eq!(after,before,"attempts leaked mappings/fds at tier {i}, diagnostic {j}");}}
    }
}

#[path = "support/spawn.rs"]
mod spawn;
