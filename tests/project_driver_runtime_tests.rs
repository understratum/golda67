#![forbid(unsafe_code)]
//! Temporary B0 harness. Artifact bytes and ELF headers are checked independently;
//! native Golda publishers never call a host compiler/linker/helper process.
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
#[test]
fn integrated_driver_rejects_unsupported_targets() {
    let p=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("selfhost/driver/project_driver.gld");
    for tier in TIERS { for target in [TargetOs::WindowsX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {
        let error=golda::compile_file_with_options(&p,target,CpuFeatures::baseline(),tier,None).err().unwrap();assert!(error.contains("E0902"),"{error}");
    }}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native {
    use super::*;
    use std::{fs,io::{BufRead,BufReader,Write},path::{Path,PathBuf},process::{Command,Output,Stdio},os::unix::fs::{PermissionsExt,symlink},sync::{OnceLock,atomic::{AtomicUsize,Ordering}}};
    static NEXT:AtomicUsize=AtomicUsize::new(0);
    struct Temp(PathBuf);impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("golda_artifact_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));fs::create_dir_all(&p).unwrap();Self(p)}}impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn exe(b:&[u8],p:&Path){fs::write(p,b).unwrap();fs::set_permissions(p,fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(c:&mut Command)->Output{for i in 0..20{match c.output(){Ok(r)=>return r,Err(e)if e.raw_os_error()==Some(26)&&i<19=>std::thread::sleep(std::time::Duration::from_millis(2)),Err(e)=>panic!("{e}")}}unreachable!()}
    fn ok(r:&Output){assert_eq!(r.status.code(),Some(0),"{} {}",String::from_utf8_lossy(&r.stdout),String::from_utf8_lossy(&r.stderr));}
    fn source(module:&str,body:&str)->String{format!("import \"{}/{module}\"\n{body}",env!("CARGO_MANIFEST_DIR"))}
    fn arts(p:&Path)->Vec<Vec<u8>>{let mut out=Vec::new();for tier in TIERS{let a=golda::compile_file_with_options(p,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();out.push(a.bytes);out.push(golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&a.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,true).unwrap());}out}
    fn tools()->&'static Vec<Vec<u8>>{static TOOLS:OnceLock<Vec<Vec<u8>>>=OnceLock::new();TOOLS.get_or_init(||arts(&Path::new(env!("CARGO_MANIFEST_DIR")).join("selfhost/driver/project_driver.gld")))}
    fn child(t:&Temp)->PathBuf {
        let p=t.0.join("child.gld");fs::write(&p,r#"fn main()->int{
assert(host_env_count()==0)
assert(host_read_byte(0)==256)
assert(host_arg_count()==3)
assert(host_arg_at(1)=="a b")
assert(host_arg_at(2)=="")
let mut data:[u8;1024]=[u8(0);1024]
for i in 0..1024{data[i]=u8(i%256)}
for i in 0..80{assert(host_write(1,&data,0,1024)==1024)
assert(host_write(2,&data,0,1024)==1024)}
return 37}
"#).unwrap();let a=golda::compile_file_with_options(&p,TargetOs::LinuxX86_64,CpuFeatures::baseline(),OptTier::O0,None).unwrap();let ready=t.0.join("готовая программа");exe(&a.bytes,&ready);ready
    }
    fn paths(t:&Temp,prefix:&str)->Vec<PathBuf>{["bs","bundle","ms","map","xs","exe","stdout","stderr"].iter().map(|n|t.0.join(format!("{prefix} {n}"))).collect()}
    fn snapshot(tool:&Path,entry:&Path,p:&[PathBuf])->Output{crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(tool))).arg("snapshot").arg(entry).args(&p[..4]), std::path::Path::new(&(tool)))}
    fn ready(tool:&Path,entry:&Path,input:&Path,p:&[PathBuf])->Output{crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(tool))).arg("run-ready").arg(entry).arg(input).args(p).args(["a b",""]).env("SHOULD_NOT_REACH_CHILD","yes"), std::path::Path::new(&(tool)))}
    fn status(r:&Output,code:i32,record:&str){assert_eq!(r.status.code(),Some(code),"{}",String::from_utf8_lossy(&r.stderr));assert!(r.stdout.is_empty());assert!(r.stderr.ends_with(record.as_bytes()),"{}",String::from_utf8_lossy(&r.stderr));}
    fn read64(bytes:&[u8],at:&mut usize)->usize{let n=u64::from_le_bytes(bytes[*at..*at+8].try_into().unwrap());*at+=8;n.try_into().unwrap()}
    fn read_map(p:&Path)->(usize,Vec<(usize,Vec<u8>,Vec<u8>)>){let b=fs::read(p).unwrap();assert_eq!(&b[..8],b"GLDMAP1\0");let mut at=8;let count=read64(&b,&mut at);let size=read64(&b,&mut at);let mut records=Vec::new();for _ in 0..count{let node=read64(&b,&mut at);let pn=read64(&b,&mut at);let sn=read64(&b,&mut at);let path=b[at..at+pn].to_vec();at+=pn;let source=b[at..at+sn].to_vec();at+=sn;records.push((node,path,source));}assert_eq!(at,b.len());(size,records)}

    #[test]
    fn adaptive_snapshot_publishes_matching_bundle_and_map_from_large_project(){
        let t=Temp::new();let entry=t.0.join("проект с пробелами.gld");let mut root=String::new();let mut expected=Vec::new();let mut originals=Vec::new();for i in 0..70{let p=t.0.join(format!("leaf{i}.gld"));let s=format!("// {} module{i}\n", "x".repeat(4100));fs::write(&p,&s).unwrap();root+=&format!("import \"leaf{i}.gld\"\n");expected.extend(s.as_bytes());expected.push(10);originals.push((p,s));}root+="// root\n";expected.extend("\n\n".repeat(70).as_bytes());expected.extend(b"// root\n\n");fs::write(&entry,&root).unwrap();assert!(expected.len()>262144);
        for(i,bytes)in tools().iter().enumerate(){let tool=t.0.join(format!("driver{i}"));exe(bytes,&tool);let p=paths(&t,&format!("out{i}"));let r=snapshot(&tool,&entry,&p);status(&r,0,"driver status 0 phase 9 completed 3 cleanup 0 diagnostic 0 wait -1\n");assert_eq!(fs::read(&p[1]).unwrap(),expected);let(size,records)=read_map(&p[3]);assert_eq!(size,expected.len());assert_eq!(records.len(),71);for(j,(id,path,src))in records[..70].iter().enumerate(){assert_eq!(*id,j+1);assert_eq!(path,originals[j].0.as_os_str().as_encoded_bytes());assert_eq!(src,originals[j].1.as_bytes());}assert_eq!(records[70],(0,entry.as_os_str().as_encoded_bytes().to_vec(),root.as_bytes().to_vec()));assert!(!p[0].exists()&&!p[2].exists());}
    }
    #[test]
    fn full_ready_pipeline_preserves_binary_capture_and_child_argv_exit(){
        let t=Temp::new();let entry=t.0.join("entry.gld");fs::write(&entry,"// deliberately NOT the child program\n").unwrap();let input=child(&t);let expected:Vec<u8>=(0..81920).map(|i|(i%256)as u8).collect();for(i,bytes)in tools().iter().enumerate(){let tool=t.0.join(format!("driver{i}"));exe(bytes,&tool);let p=paths(&t,&format!("out{i}"));let r=ready(&tool,&entry,&input,&p);status(&r,37,"driver status 0 phase 9 completed 31 cleanup 0 diagnostic 0 wait 9472\n");assert_eq!(fs::read(&p[4+1]).unwrap(),fs::read(&input).unwrap());for j in [6,7]{assert_eq!(fs::read(&p[j]).unwrap(),expected);assert_eq!(fs::metadata(&p[j]).unwrap().permissions().mode()&0o111,0);}assert_eq!(fs::metadata(&p[5]).unwrap().permissions().mode()&0o777,0o700);assert!(!p[0].exists()&&!p[2].exists()&&!p[4].exists());}
    }
    #[test]
    fn partial_completion_and_collisions_never_clobber_or_launch_early(){
        let t=Temp::new();let entry=t.0.join("entry.gld");fs::write(&entry,"// root\n").unwrap();let input=child(&t);for(i,bytes)in tools().iter().enumerate(){let tool=t.0.join(format!("driver{i}"));exe(bytes,&tool);
            for(index,phase,bits)in[(1,4,0),(3,5,1),(5,6,3),(6,7,7),(7,7,7)]{let p=paths(&t,&format!("{i}-{index}"));fs::write(&p[index],b"preserve").unwrap();let r=ready(&tool,&entry,&input,&p);status(&r,1,&format!("driver status -17 phase {phase} completed {bits} cleanup 0 diagnostic 0 wait -1\n"));assert_eq!(fs::read(&p[index]).unwrap(),b"preserve");assert!(!p[0].exists()&&!p[2].exists()&&!p[4].exists());if index==7{assert!(!p[6].exists());}if index<6{assert!(!p[6].exists()&&!p[7].exists());}}
            let mut p=paths(&t,&format!("{i}-alias"));p[7]=p[6].clone();status(&ready(&tool,&entry,&input,&p),1,"driver status -17 phase 7 completed 7 cleanup 0 diagnostic 0 wait -1\n");assert!(!p[6].exists());
            let p=paths(&t,&format!("{i}-link"));symlink(&entry,&p[6]).unwrap();status(&ready(&tool,&entry,&input,&p),1,"driver status -17 phase 7 completed 7 cleanup 0 diagnostic 0 wait -1\n");assert_eq!(fs::read(&entry).unwrap(),b"// root\n");
        }
    }
    #[test]
    fn load_failures_keep_import_diagnostic_and_create_no_stages(){
        let t=Temp::new();let entry=t.0.join("bad\nentry.gld");fs::write(&entry,"import \"missing.gld\"\n").unwrap();for(i,bytes)in tools().iter().enumerate(){let tool=t.0.join(format!("driver{i}"));exe(bytes,&tool);let p=paths(&t,&format!("{i}-load"));let r=snapshot(&tool,&entry,&p);status(&r,1,"driver status -2 phase 3 completed 0 cleanup 0 diagnostic 0 wait -1\n");let s=String::from_utf8(r.stderr).unwrap();assert!(s.contains("import anchor ")&&s.contains("candidate ")&&s.contains("\\x0a"));for path in &p{assert!(!path.exists());}status(&snapshot(&tool,&p[0],&p),1,"driver status -2 phase 3 completed 0 cleanup 0 diagnostic 0 wait -1\n");assert!(!p[0].exists());assert_eq!(crate::spawn::output_command(&mut crate::spawn::executable_command(std::path::Path::new(&(&tool))), std::path::Path::new(&(&tool))).status.code(),Some(64));assert_eq!(crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg("compile"), std::path::Path::new(&(&tool))).status.code(),Some(64));}
    }
    #[test]
    fn missing_and_invalid_ready_executables_are_not_source_compilation(){
        let t=Temp::new();let entry=t.0.join("entry");fs::write(&entry,b"this source is not parsed as a Golda program").unwrap();let invalid=t.0.join("invalid");fs::write(&invalid,[255,0,254]).unwrap();for(i,bytes)in tools().iter().enumerate(){let tool=t.0.join(format!("driver{i}"));exe(bytes,&tool);let p=paths(&t,&format!("{i}-missing"));status(&ready(&tool,&entry,&t.0.join("missing"),&p),1,"driver status -2 phase 6 completed 3 cleanup 0 diagnostic 0 wait -1\n");assert!(!p[5].exists()&&!p[6].exists());let p=paths(&t,&format!("{i}-invalid"));status(&ready(&tool,&entry,&invalid,&p),1,"driver status -8 phase 8 completed 15 cleanup 0 diagnostic 0 wait -1\n");assert_eq!(fs::read(&p[5]).unwrap(),[255,0,254]);assert_eq!(fs::metadata(&p[6]).unwrap().len(),0);assert_eq!(fs::metadata(&p[7]).unwrap().len(),0);}
    }
    #[test]
    fn allocator_failures_release_every_partial_owner_before_any_publication(){
        let t=Temp::new();let entry=t.0.join("entry");fs::write(&entry,"// root\n").unwrap();let large=t.0.join("large");fs::write(&large,format!("// {}\n","x".repeat(3*1024*1024))).unwrap();
        for(i,bytes)in tools().iter().enumerate(){let tool=t.0.join(format!("driver{i}"));exe(bytes,&tool);
            for period in 1..=6{let p=paths(&t,&format!("{i}-{period}"));let report=t.0.join("trace.json");let mut c=Command::new("python3");c.arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/linux_syscall_fault.py")).arg(&report).arg(period.to_string()).args(["0","0"]).arg(&tool).arg("snapshot").arg(&entry).args(&p[..4]);let r=run(&mut c);assert_eq!(r.status.code(),Some(1));assert_eq!(r.stderr,b"driver status -12 phase 2 completed 0 cleanup 0 diagnostic 0 wait -1\n");let stats=fs::read_to_string(&report).unwrap();assert!(stats.contains(&format!("\"mmap\": {period}"))&&stats.contains(&format!("\"munmap\": {}",period-1)),"{stats}");for path in &p{assert!(!path.exists());}}
            let p=paths(&t,&format!("{i}-rlimit"));let trace=t.0.join("real-limit.json");let r=run(Command::new("python3").arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/linux_syscall_fault.py")).arg(&trace).args(["0","0","25165824"]).arg(&tool).arg("snapshot").arg(&large).args(&p[..4]));assert_eq!(r.status.code(),Some(1));assert_eq!(r.stderr,b"driver status -12 phase 2 completed 0 cleanup 0 diagnostic 0 wait -1\n");let stats=fs::read_to_string(trace).unwrap();assert!(stats.contains("\"injected\": 0")&&stats.contains("\"mmap_failed\": 1"),"{stats}");for path in &p{assert!(!path.exists());}
        }
    }
    #[test]
    fn capacity_and_diagnostic_failure_remain_distinct_and_return_all_resources(){
        let t=Temp::new();let p=t.0.join("measured.gld");fs::write(&p,source("selfhost/driver/project_driver_run.gld",r#"
fn main()->int{
let initial:[int;4]=[1,32,16,32]
let limits:[int;4]=[4,4096,4096,4096]
let mut report:[int;5]=[0,0,0,0,-1]
println("ready")
assert(host_read_byte(0)==65)
for round in 0..16{
let good=project_driver_snapshot(host_arg_at(1),host_arg_at(3),host_arg_at(4),host_arg_at(5),host_arg_at(6),&initial,&limits,-1,&mut report)
assert(good==0 and report[3]==3 and report[2]==0)
let argv:[u8;7]=[u8(120),u8(0),u8(97),u8(32),u8(98),u8(0),u8(0)]
assert(project_driver_run_ready(host_arg_at(7),host_arg_at(8),host_arg_at(9),&argv,host_arg_at(10),host_arg_at(11),&mut report)==0)
assert(report[3]==31 and report[4]==9472)
assert(host_remove(host_arg_at(9),0)==0 and host_remove(host_arg_at(10),0)==0 and host_remove(host_arg_at(11),0)==0)
assert(host_remove(host_arg_at(4),0)==0 and host_remove(host_arg_at(6),0)==0)
let cap=project_driver_snapshot(host_arg_at(1),host_arg_at(3),host_arg_at(4),host_arg_at(5),host_arg_at(6),&initial,&initial,-1,&mut report)
assert(cap<0 and report[0]==3 and report[3]==0 and report[2]==-9)
let missing=project_driver_snapshot(host_arg_at(2),host_arg_at(3),host_arg_at(4),host_arg_at(5),host_arg_at(6),&initial,&limits,-1,&mut report)
assert(missing==-2 and report[0]==3 and report[3]==0 and report[2]==-9)
}
println("done")
assert(host_read_byte(0)==66)
return 0}
"#)).unwrap();let entry=t.0.join("entry");fs::write(&entry,"// source bigger than initial sixteen-byte limit\n").unwrap();let ready=child(&t);
        fn resources(pid:u32)->(u64,usize){let bytes=fs::read_to_string(format!("/proc/{pid}/maps")).unwrap().lines().map(|l|{let(a,b)=l.split_whitespace().next().unwrap().split_once('-').unwrap();u64::from_str_radix(b,16).unwrap()-u64::from_str_radix(a,16).unwrap()}).sum();(bytes,fs::read_dir(format!("/proc/{pid}/fd")).unwrap().count())}
        for(i,bytes)in arts(&p).iter().enumerate(){let tool=t.0.join(format!("measured{i}"));exe(bytes,&tool);let paths=paths(&t,&format!("measured{i}"));let mut c=crate::spawn::executable_command(std::path::Path::new(&(&tool)));c.arg(&entry).arg(t.0.join("missing")).args(&paths[..4]).arg(&ready).args(&paths[4..]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());let mut child=crate::spawn::try_spawn_command(&mut c, std::path::Path::new(&(&tool))).unwrap_or_else(|error| panic!("{error}"));let mut output=BufReader::new(child.stdout.take().unwrap());let mut line=String::new();output.read_line(&mut line).unwrap();assert_eq!(line,"ready\n");let before=resources(child.id());child.stdin.as_mut().unwrap().write_all(b"A").unwrap();line.clear();output.read_line(&mut line).unwrap();assert_eq!(line,"done\n");let after=resources(child.id());child.stdin.take().unwrap().write_all(b"B").unwrap();ok(&child.wait_with_output().unwrap());assert_eq!(before,after);for p in &paths{assert!(!p.exists());}}
    }
    #[test]
    fn publication_fault_preserves_primary_cleanup_and_completed_prefix(){
        let t=Temp::new();let entry=t.0.join("entry");fs::write(&entry,"// root\n").unwrap();
        fn patch(b:&mut[u8],number:u32){let mut needle=vec![0xb8];needle.extend(number.to_le_bytes());needle.extend([0x0f,0x05]);let found:Vec<_>=b.windows(needle.len()).enumerate().filter_map(|(i,w)|(w==needle).then_some(i)).collect();assert_eq!(found.len(),1);b[found[0]+1..found[0]+5].copy_from_slice(&999999u32.to_le_bytes());}
        for(i,bytes)in tools().iter().enumerate(){let tool=t.0.join(format!("fault{i}"));let p=paths(&t,&format!("fault{i}"));let mut broken=bytes.clone();patch(&mut broken,316);exe(&broken,&tool);status(&snapshot(&tool,&entry,&p),1,"driver status -38 phase 4 completed 0 cleanup 0 diagnostic 0 wait -1\n");assert!(!p[0].exists()&&!p[1].exists()&&!p[2].exists()&&!p[3].exists());let mut broken=bytes.clone();patch(&mut broken,263);exe(&broken,&tool);fs::write(&p[1],b"preserve").unwrap();status(&snapshot(&tool,&entry,&p),1,"driver status -17 phase 4 completed 0 cleanup -38 diagnostic 0 wait -1\n");assert_eq!(fs::read(&p[1]).unwrap(),b"preserve");assert!(p[0].exists());}
    }
    #[test]
    fn signal_termination_is_a_wait_result_not_a_negative_host_errno(){
        let t=Temp::new();let entry=t.0.join("entry");fs::write(&entry,"// root\n").unwrap();let input=child(&t);let mut image=fs::read(&input).unwrap();let entry_address=u64::from_le_bytes(image[24..32].try_into().unwrap());let phoff=u64::from_le_bytes(image[32..40].try_into().unwrap())as usize;let vaddr=u64::from_le_bytes(image[phoff+16..phoff+24].try_into().unwrap());let offset=u64::from_le_bytes(image[phoff+8..phoff+16].try_into().unwrap());let at=(entry_address-vaddr+offset)as usize;image[at..at+2].copy_from_slice(&[0x0f,0x0b]);fs::write(&input,&image).unwrap();
        for(i,bytes)in tools().iter().enumerate(){let tool=t.0.join(format!("signal{i}"));exe(bytes,&tool);let p=paths(&t,&format!("signal{i}"));let r=crate::spawn::output_command(crate::spawn::executable_command(std::path::Path::new(&(&tool))).current_dir(&t.0).arg("run-ready").arg(&entry).arg(&input).args(&p), std::path::Path::new(&(&tool)));assert_eq!(r.status.code(),Some(132));assert!(r.stdout.is_empty());let s=String::from_utf8(r.stderr).unwrap();assert!(s.starts_with("driver status 0 phase 9 completed 31 cleanup 0 diagnostic 0 wait "));let raw:i32=s.split_whitespace().last().unwrap().parse().unwrap();assert_eq!(raw&127,4);}
    }

}

#[path = "support/spawn.rs"]
mod spawn;
