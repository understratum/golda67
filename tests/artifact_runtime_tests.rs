#![forbid(unsafe_code)]
//! Temporary B0 harness. Artifact bytes and ELF headers are checked independently;
//! native Golda publishers never call a host compiler/linker/helper process.
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
#[test]
fn artifact_host_target_and_nominal_byte_contracts_fail_closed(){
    let p=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("selfhost/driver/artifact_copy.gld");
    for tier in TIERS{
        for target in [TargetOs::WindowsX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{let e=golda::compile_file_with_options(&p,target,CpuFeatures::baseline(),tier,None).err().unwrap();assert!(e.contains("E0902"),"{e}");}
        let bad=format!(r#"import "{}/runtime/host/linux_artifact.gld"
fn main()->int{{let bytes:[int;1]=[0]
let r=host_artifact_publish("a","b",&bytes,1,HostArtifactKind::Binary)
return r.status}}"#,env!("CARGO_MANIFEST_DIR"));
        assert!(golda::compile_source_with_options(&bad,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).is_err());
    }
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native{
    use super::*;
    use std::{fs,io::{BufRead,BufReader,Write},path::{Path,PathBuf},process::{Command,Output,Stdio},os::unix::fs::{PermissionsExt,symlink},sync::{OnceLock,atomic::{AtomicUsize,Ordering}}};
    static NEXT:AtomicUsize=AtomicUsize::new(0);
    struct Temp(PathBuf);impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("golda_artifact_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));fs::create_dir_all(&p).unwrap();Self(p)}}impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn exe(b:&[u8],p:&Path){fs::write(p,b).unwrap();fs::set_permissions(p,fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(c:&mut Command)->Output{for i in 0..20{match c.output(){Ok(r)=>return r,Err(e)if e.raw_os_error()==Some(26)&&i<19=>std::thread::sleep(std::time::Duration::from_millis(2)),Err(e)=>panic!("{e}")}}unreachable!()}
    fn ok(r:&Output){assert_eq!(r.status.code(),Some(0),"{} {}",String::from_utf8_lossy(&r.stdout),String::from_utf8_lossy(&r.stderr));}
    fn source(module:&str,body:&str)->String{format!("import \"{}/{module}\"\n{body}",env!("CARGO_MANIFEST_DIR"))}
    fn arts(p:&Path)->Vec<Vec<u8>>{let mut out=Vec::new();for tier in TIERS{let a=golda::compile_file_with_options(p,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();out.push(a.bytes);out.push(golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&a.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,true).unwrap());}out}
    fn tools()->&'static Vec<Vec<u8>>{static TOOLS:OnceLock<Vec<Vec<u8>>>=OnceLock::new();TOOLS.get_or_init(||arts(&Path::new(env!("CARGO_MANIFEST_DIR")).join("selfhost/driver/artifact_copy.gld")))}
    fn array(b:&[u8])->String{format!("[{}]",b.iter().map(|v|format!("u8({v})")).collect::<Vec<_>>().join(","))}
    // Independent Linux x86 code fixture: two write syscalls + exit(37), binary
    // stdout/stderr in RIP-relative payload. It is NOT a source compiler.
    fn code()->Vec<u8>{let mut code=Vec::new();let mut patches=Vec::new();for(fd,data)in[(1u32,vec![0,255,65,10]),(2u32,vec![254,0,66,10])]{code.push(0xb8);code.extend(1u32.to_le_bytes());code.push(0xbf);code.extend(fd.to_le_bytes());code.extend([0x48,0x8d,0x35]);let at=code.len();code.extend([0;4]);code.push(0xba);code.extend((data.len() as u32).to_le_bytes());code.extend([0x0f,0x05]);patches.push((at,data));}code.push(0xbf);code.extend(37u32.to_le_bytes());code.push(0xb8);code.extend(60u32.to_le_bytes());code.extend([0x0f,0x05]);for(at,data)in patches{let target=code.len();code[at..at+4].copy_from_slice(&((target-at-4)as i32).to_le_bytes());code.extend(data);}code}
    fn le16(b:&[u8],at:usize)->u16{u16::from_le_bytes(b[at..at+2].try_into().unwrap())}
    fn le32(b:&[u8],at:usize)->u32{u32::from_le_bytes(b[at..at+4].try_into().unwrap())}
    fn le64(b:&[u8],at:usize)->u64{u64::from_le_bytes(b[at..at+8].try_into().unwrap())}

    #[test]
    fn native_elf_publisher_emits_independent_headers_and_runs_binary_stdio_child(){
        let t=Temp::new();let payload=[vec![0x0f,0x0b],code()].concat();let p=t.0.join("elf.gld");let body=format!(r#"
import "{}/runtime/host/linux_process.gld"
fn main()->int{{
let code:[u8;{}]={}
let result=host_elf64_publish(host_arg_at(1),host_arg_at(2),&code,2)
assert(result.status==0 and result.cleanup==0)
let mut argv:[u8;4096]=[u8(0);4096]
let used=host_argv_append(&mut argv,0,host_arg_at(2)).unwrap_or(-1)
assert(used>0)
assert(host_run_to_files(host_arg_at(2),(&argv).slice(0,used),host_arg_at(3),host_arg_at(4)).unwrap_or(-1)==9472)
return 0}}
"#,env!("CARGO_MANIFEST_DIR"),payload.len(),array(&payload));fs::write(&p,source("runtime/host/linux_elf64_artifact.gld",&body)).unwrap();
        for(i,bytes)in arts(&p).iter().enumerate(){let tool=t.0.join(format!("tool{i}"));exe(bytes,&tool);let stage=t.0.join(format!("stage{i}"));let dest=t.0.join(format!("исполняемый файл {i}"));let stdout=t.0.join("stdout");let stderr=t.0.join("stderr");ok(&crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&stage).arg(&dest).arg(&stdout).arg(&stderr), std::path::Path::new(&(&tool))));assert!(!stage.exists());assert_eq!(fs::read(&stdout).unwrap(),[0,255,65,10]);assert_eq!(fs::read(&stderr).unwrap(),[254,0,66,10]);assert_eq!(fs::metadata(&dest).unwrap().permissions().mode()&0o777,0o700);let image=fs::read(&dest).unwrap();assert_eq!(&image[..7],b"\x7fELF\x02\x01\x01");assert_eq!((le16(&image,16),le16(&image,18),le32(&image,20)),(2,62,1));assert_eq!(le64(&image,24),0x400000+178);assert_eq!((le64(&image,32),le64(&image,40)),(64,0));assert_eq!((le16(&image,52),le16(&image,54),le16(&image,56),le16(&image,60)),(64,56,2,0));assert_eq!((le32(&image,64),le32(&image,68)),(1,5));assert_eq!(le64(&image,72),0);assert_eq!(le64(&image,80),0x400000);assert_eq!(le64(&image,96),image.len()as u64);assert_eq!(le64(&image,104),image.len()as u64);assert_eq!(le64(&image,112),4096);assert_eq!((le32(&image,120),le32(&image,124)),(0x6474e551,6));assert_eq!(le64(&image,168),16);assert_eq!(&image[176..],payload);}
    }

    #[test]
    fn executable_permission_is_not_a_claim_of_valid_machine_code(){
        let t=Temp::new();let p=t.0.join("invalid_exec.gld");let body=format!(r#"import "{}/runtime/host/linux_process.gld"
fn main()->int{{
let bytes:[u8;3]=[u8(255),u8(0),u8(254)]
let result=host_artifact_publish(host_arg_at(1),host_arg_at(2),&bytes,3,HostArtifactKind::Executable)
assert(result.status==0 and result.cleanup==0)
let argv:[u8;2]=[u8(120),u8(0)]
assert(host_run(host_arg_at(2),&argv,0,1,2)==-8)
return 0}}
"#,env!("CARGO_MANIFEST_DIR"));fs::write(&p,source("runtime/host/linux_artifact.gld",&body)).unwrap();for(i,bytes)in arts(&p).iter().enumerate(){let tool=t.0.join(format!("invalid_exec{i}"));exe(bytes,&tool);let stage=t.0.join(format!("stage{i}"));let dest=t.0.join(format!("notELF{i}"));ok(&crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&stage).arg(&dest), std::path::Path::new(&(&tool))));assert_eq!(fs::read(&dest).unwrap(),[255,0,254]);assert!(!stage.exists());}
    }

    #[test]
    fn streaming_binary_cli_preserves_all_bytes_large_inputs_collisions_and_modes(){
        let t=Temp::new();let input=t.0.join("вход с пробелами.bin");let data:Vec<u8>=(0..4*1024*1024+17).map(|n|(n%256)as u8).collect();fs::write(&input,&data).unwrap();let stage=t.0.join("stage");let dest=t.0.join("out.bin");
        for(i,bytes)in tools().iter().enumerate(){let tool=t.0.join(format!("copy{i}"));exe(bytes,&tool);ok(&crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg("binary").arg(&input).arg(&stage).arg(&dest), std::path::Path::new(&(&tool))));assert_eq!(fs::read(&dest).unwrap(),data);assert_eq!(fs::metadata(&dest).unwrap().permissions().mode()&0o111,0);assert!(!stage.exists());let collision=crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg("executable").arg(&input).arg(&stage).arg(&dest), std::path::Path::new(&(&tool)));assert_eq!(collision.status.code(),Some(1));assert_eq!(collision.stderr,b"artifact publication failed\n-17\n");assert_eq!(fs::read(&dest).unwrap(),data);assert_eq!(fs::metadata(&dest).unwrap().permissions().mode()&0o111,0);assert!(!stage.exists());fs::remove_file(&dest).unwrap();symlink(&input,&dest).unwrap();assert_eq!(crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg("binary").arg(&input).arg(&stage).arg(&dest), std::path::Path::new(&(&tool))).status.code(),Some(1));assert_eq!(fs::read(&input).unwrap(),data);fs::remove_file(&dest).unwrap();assert_eq!(crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg("binary").arg(&stage).arg(&stage).arg(&dest), std::path::Path::new(&(&tool))).status.code(),Some(1));assert!(!stage.exists()&&!dest.exists());let ready=t.0.join("ready ELF");ok(&crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg("executable").arg(&tool).arg(&stage).arg(&ready), std::path::Path::new(&(&tool))));assert_eq!(fs::read(&ready).unwrap(),*bytes);assert_eq!(fs::metadata(&ready).unwrap().permissions().mode()&0o777,0o700);assert_eq!(crate::spawn::output_command(&mut crate::spawn::executable_command(std::path::Path::new(&(&ready))), std::path::Path::new(&(&ready))).status.code(),Some(64));fs::remove_file(&ready).unwrap();assert_eq!(crate::spawn::output_command(&mut crate::spawn::executable_command(std::path::Path::new(&(&tool))), std::path::Path::new(&(&tool))).status.code(),Some(64));assert_eq!(crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).args(["guess","a","b","c"]), std::path::Path::new(&(&tool))).status.code(),Some(64));}
    }

    #[test]
    fn stream_limit_accepts_exact_eof_but_rolls_back_overflow_and_invalid_input(){
        let t=Temp::new();let p=t.0.join("bounded.gld");fs::write(&p,source("runtime/host/linux_artifact.gld",r#"
fn main()->int{
let mut bytes:[u8;3]=[u8(0);3]
let result=host_artifact_publish_file(host_arg_at(1),host_arg_at(2),host_arg_at(3),&mut bytes,8,HostArtifactKind::Binary)
print_int(result.status)
print("|")
print_int(result.cleanup)
return 0}
"#)).unwrap();let input=t.0.join("input");let stage=t.0.join("stage");let dest=t.0.join("out");for(i,bytes)in arts(&p).iter().enumerate(){let tool=t.0.join(format!("bounded{i}"));exe(bytes,&tool);for(size,status)in[(0,"0|0"),(8,"0|0"),(9,"-27|0")]{fs::write(&input,vec![255;size]).unwrap();let r=crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&input).arg(&stage).arg(&dest), std::path::Path::new(&(&tool)));ok(&r);assert_eq!(r.stdout,status.as_bytes());assert!(!stage.exists());if size<=8{assert_eq!(fs::read(&dest).unwrap(),vec![255;size]);fs::remove_file(&dest).unwrap();}else{assert!(!dest.exists());}}let r=crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&t.0).arg(&stage).arg(&dest), std::path::Path::new(&(&tool)));ok(&r);assert_eq!(r.stdout,b"-21|0");assert!(!stage.exists()&&!dest.exists());}
    }

    #[test]
    fn artifact_faults_never_publish_partial_bytes_or_hide_cleanup_failure(){
        let t=Temp::new();let input=t.0.join("input");fs::write(&input,b"\0binary\xffdata").unwrap();let stage=t.0.join("stage");let dest=t.0.join("destination");
        fn patch(b:&mut[u8],number:u32){let mut needle=vec![0xb8];needle.extend(number.to_le_bytes());needle.extend([0x0f,0x05]);let found:Vec<_>=b.windows(needle.len()).enumerate().filter_map(|(i,w)|(w==needle).then_some(i)).collect();assert_eq!(found.len(),1);b[found[0]+1..found[0]+5].copy_from_slice(&999999u32.to_le_bytes());}
        for(i,bytes)in tools().iter().enumerate(){let tool=t.0.join(format!("fault{i}"));for number in [3,90,316]{let mut broken=bytes.clone();patch(&mut broken,number);exe(&broken,&tool);let r=crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg("executable").arg(&input).arg(&stage).arg(&dest), std::path::Path::new(&(&tool)));assert_eq!(r.status.code(),Some(1));assert_eq!(r.stderr,b"artifact publication failed\n-38\n");assert!(!stage.exists()&&!dest.exists());}
            exe(bytes,&tool);let report=t.0.join("write-fault.json");let r=run(Command::new("python3").arg("tests/support/linux_stage_write_fault.py").arg(&report).arg(&tool).arg("binary").arg(&input).arg(&stage).arg(&dest));assert_eq!(r.status.code(),Some(1));assert_eq!(r.stderr,b"artifact publication failed\n-38\n");assert!(fs::read_to_string(&report).unwrap().contains("\"injected\": 1"));assert!(!stage.exists()&&!dest.exists());
            fs::write(&dest,b"preserve").unwrap();let mut broken=bytes.clone();patch(&mut broken,263);exe(&broken,&tool);let r=crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg("binary").arg(&input).arg(&stage).arg(&dest), std::path::Path::new(&(&tool)));assert_eq!(r.status.code(),Some(1));assert_eq!(r.stderr,b"artifact publication failed\n-17\nartifact cleanup failed\n-38\n");assert_eq!(fs::read(&dest).unwrap(),b"preserve");assert_eq!(fs::read(&stage).unwrap(),b"\0binary\xffdata");fs::remove_file(&stage).unwrap();fs::remove_file(&dest).unwrap();
        }
    }

    #[test]
    fn repeated_binary_publication_returns_every_fd_and_mapping_before_return(){
        let t=Temp::new();let input=t.0.join("input");fs::write(&input,vec![255;65537]).unwrap();let stage=t.0.join("stage");let dest=t.0.join("destination");let p=t.0.join("reuse.gld");fs::write(&p,source("runtime/host/linux_artifact.gld",r#"
fn main()->int{
let mut scratch:[u8;512]=[u8(0);512]
println("ready")
assert(host_read_byte(0)==65)
for round in 0..32{
let first=host_artifact_publish_file(host_arg_at(1),host_arg_at(2),host_arg_at(3),&mut scratch,1048576,HostArtifactKind::Binary)
assert(first.status==0 and first.cleanup==0)
let collision=host_artifact_publish_file(host_arg_at(1),host_arg_at(2),host_arg_at(3),&mut scratch,1048576,HostArtifactKind::Executable)
assert(collision.status==-17 and collision.cleanup==0)
assert(host_remove(host_arg_at(3),0)==0)
let missing=host_artifact_publish_file(host_arg_at(2),host_arg_at(2),host_arg_at(3),&mut scratch,1048576,HostArtifactKind::Binary)
assert(missing.status==-2 and missing.cleanup==0)
}
println("done")
assert(host_read_byte(0)==66)
return 0}
"#)).unwrap();
        fn resources(pid:u32)->(u64,usize){let bytes=fs::read_to_string(format!("/proc/{pid}/maps")).unwrap().lines().map(|l|{let(a,b)=l.split_whitespace().next().unwrap().split_once('-').unwrap();u64::from_str_radix(b,16).unwrap()-u64::from_str_radix(a,16).unwrap()}).sum();(bytes,fs::read_dir(format!("/proc/{pid}/fd")).unwrap().count())}
        for(i,bytes)in arts(&p).iter().enumerate(){let tool=t.0.join(format!("reuse{i}"));exe(bytes,&tool);let mut child=None;'golda_spawn_1: {
    match  crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&input).arg(&stage).arg(&dest).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()), std::path::Path::new(&(&tool))) {
Ok(c)=>{child=Some(c);break 'golda_spawn_1},Err(e)=>panic!("{e}")
    }
}let mut child=child.unwrap();let mut output=BufReader::new(child.stdout.take().unwrap());let mut line=String::new();output.read_line(&mut line).unwrap();assert_eq!(line,"ready\n");let before=resources(child.id());child.stdin.as_mut().unwrap().write_all(b"A").unwrap();line.clear();output.read_line(&mut line).unwrap();assert_eq!(line,"done\n");let after=resources(child.id());child.stdin.take().unwrap().write_all(b"B").unwrap();ok(&child.wait_with_output().unwrap());assert_eq!(before,after);assert!(!stage.exists()&&!dest.exists());}
    }

    fn map_tool(t:&Temp)->Vec<Vec<u8>>{let p=t.0.join("map.gld");fs::write(&p,source("selfhost/driver/project_map_artifact.gld",r#"
import "../../runtime/host/linux_source_io.gld"
fn main()->int{
let mut image:[u8;4096]=[u8(0);4096]
let mut paths:[u8;4096]=[u8(90);4096]
let mut sources:[u8;4096]=[u8(90);4096]
let mut nodes:[int;128]=[90;128]
let mut order:[int;16]=[90;16]
let used=host_read_buffer(host_arg_at(1),&mut image).unwrap_or(-1)
assert(used>=0)
match project_map_artifact_decode((&image).slice(0,used),&mut paths,&mut sources,&mut nodes,&mut order){
Err(error)=>{assert(paths[0]==90 and sources[0]==90 and nodes[0]==90 and order[0]==90)
print_int(error)
return 0},
Ok(count)=>{
let table:&[int]=(&nodes).slice(0,count*8)
let sequence:&[int]=(&order).slice(0,count)
let location=project_map_locate(&paths,&sources,table,sequence,0).unwrap_or(ProjectLocation::{node:-1,source:-1,kind:-1,line:-1,column:-1})
assert(location.node==1 and location.source==0 and location.kind==1)
let result=project_map_artifact_publish(host_arg_at(2),host_arg_at(3),&paths,&sources,table,sequence)
assert(result.status==0 and result.cleanup==0)
assert(project_emit_mapped(1,&paths,&sources,table,sequence).is_ok())
return 0},}
}
"#).replace("import \"../../runtime/host/linux_source_io.gld\"","")).unwrap();arts(&p)}
    fn snapshot()->Vec<u8>{let mut out=b"GLDMAP1\0".to_vec();out.extend(2u64.to_le_bytes());out.extend(5u64.to_le_bytes());for(node,path,source)in[(1u64,b"dep".as_slice(),b"A".as_slice()),(0,b"root",b"import \"dep\";B")]{out.extend(node.to_le_bytes());out.extend((path.len()as u64).to_le_bytes());out.extend((source.len()as u64).to_le_bytes());out.extend(path);out.extend(source);}out}

    #[test]
    fn persisted_map_roundtrips_exact_versioned_bytes_and_original_module_identity(){
        let t=Temp::new();let image=snapshot();let input=t.0.join("snapshot");let stage=t.0.join("stage");let dest=t.0.join("map.bin");fs::write(&input,&image).unwrap();for(i,bytes)in map_tool(&t).iter().enumerate(){let tool=t.0.join(format!("map{i}"));exe(bytes,&tool);let r=crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&input).arg(&stage).arg(&dest), std::path::Path::new(&(&tool)));ok(&r);assert_eq!(r.stdout,b"A\n\nB\n");assert_eq!(fs::read(&dest).unwrap(),image);assert_eq!(fs::metadata(&dest).unwrap().permissions().mode()&0o111,0);assert!(!stage.exists());fs::remove_file(&dest).unwrap();}
    }

    #[test]
    fn malformed_persisted_map_rejects_truncation_overflow_duplicates_and_trailing_bytes_without_mutation(){
        let t=Temp::new();let valid=snapshot();let mut cases=vec![valid[..23].to_vec(),valid[..valid.len()-1].to_vec()];let mut wrong=valid.clone();wrong[0]=0;cases.push(wrong);let mut trailing=valid.clone();trailing.push(0);cases.push(trailing);let mut duplicate=valid.clone();let second=24+24+3+1;duplicate[second..second+8].copy_from_slice(&1u64.to_le_bytes());cases.push(duplicate);let mut huge=valid.clone();huge[32..40].copy_from_slice(&u64::MAX.to_le_bytes());cases.push(huge);let mut bad_total=valid.clone();bad_total[16]=6;cases.push(bad_total);let mut bad_utf8=valid.clone();bad_utf8[51]=255;cases.push(bad_utf8);
        let input=t.0.join("snapshot");for(i,bytes)in map_tool(&t).iter().enumerate(){let tool=t.0.join(format!("invalid{i}"));exe(bytes,&tool);for(case,data)in cases.iter().enumerate(){fs::write(&input,data).unwrap();let stage=t.0.join(format!("stage{case}"));let dest=t.0.join(format!("out{case}"));let r=crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&input).arg(&stage).arg(&dest), std::path::Path::new(&(&tool)));ok(&r);assert!(r.stdout.starts_with(b"-"),"{}",String::from_utf8_lossy(&r.stdout));assert!(!stage.exists()&&!dest.exists());}}
    }
}

#[path = "support/spawn.rs"]
mod spawn;
