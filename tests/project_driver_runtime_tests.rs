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
            for(index,phase,bits)in[(1,4,0),(3,5,0),(5,6,3),(6,7,7),(7,7,7)]{let p=paths(&t,&format!("{i}-{index}"));fs::write(&p[index],b"preserve").unwrap();let r=ready(&tool,&entry,&input,&p);status(&r,1,&format!("driver status -17 phase {phase} completed {bits} cleanup 0 diagnostic 0 wait -1\n"));assert_eq!(fs::read(&p[index]).unwrap(),b"preserve");assert!(!p[0].exists()&&!p[2].exists()&&!p[4].exists());if index==3{assert!(!p[1].exists(),"bundle and map are never committed apart");}if index==7{assert!(!p[6].exists());}if index<6{assert!(!p[6].exists()&&!p[7].exists());}}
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
    fn binding_policy_refuses_symlink_and_dot_dot_paths_without_publishing(){
        let t=Temp::new();let deep=t.0.join("deep dir");fs::create_dir(&deep).unwrap();
        let sibling=t.0.join("sibling dir");fs::create_dir(&sibling).unwrap();let outside=sibling.join("outside.gld");fs::write(&outside,"// outside\n").unwrap();
        fs::write(deep.join("entry.gld"),"import \"../sibling dir/outside.gld\"\n// root\n").unwrap();
        let alias=deep.join("aliased module.gld");symlink(&outside,&alias).unwrap();
        fs::write(deep.join("linked.gld"),"import \"aliased module.gld\"\n// root\n").unwrap();
        fs::write(deep.join("plain.gld"),"import \"outside.gld\"\n// root\n").unwrap();fs::write(deep.join("outside.gld"),"// plain\n").unwrap();
        for(i,bytes)in tools().iter().enumerate(){let tool=t.0.join(format!("bind{i}"));exe(bytes,&tool);
            // A recorded path with a dot-dot component is refused with the kernel
            // confinement errno, before any descriptor is opened for the policy pass.
            let p=paths(&t,&format!("{i}-dots"));
            status(&snapshot(&tool,&deep.join("entry.gld"),&p),1,"driver status -18 phase 3 completed 0 cleanup 0 diagnostic 0 wait -1\n");
            for path in &p{assert!(!path.exists());}
            // A symlinked dependency loads (the loader reads through the link) but the
            // policy open refuses every symlink component, so nothing is published.
            let p=paths(&t,&format!("{i}-alias"));
            status(&snapshot(&tool,&deep.join("linked.gld"),&p),1,"driver status -40 phase 3 completed 0 cleanup 0 diagnostic 0 wait -1\n");
            for path in &p{assert!(!path.exists());}
            // A relative entry anchors the policy at the cwd and still publishes both
            // names; confinement is not an absolute-path-only privilege.
            let p=paths(&t,&format!("{i}-cwd"));
            let mut c=crate::spawn::executable_command(Path::new(&tool));c.current_dir(&deep).arg("snapshot").arg("plain.gld").args(&p[..4]);
            status(&crate::spawn::output_command(&mut c,Path::new(&tool)),0,"driver status 0 phase 9 completed 3 cleanup 0 diagnostic 0 wait -1\n");
            let(size,records)=read_map(&p[3]);assert_eq!(records.len(),2);assert_eq!(size,fs::read(&p[1]).unwrap().len());
            assert!(String::from_utf8_lossy(&records[0].1).ends_with("outside.gld"));assert!(String::from_utf8_lossy(&records[1].1).ends_with("plain.gld"));
        }
    }
    #[test]
    fn identity_gate_reforges_stale_records_without_leaving_descriptors(){
        let t=Temp::new();let dir=t.0.join("dir with space");fs::create_dir(&dir).unwrap();
        let sibling=t.0.join("sibling dir");fs::create_dir(&sibling).unwrap();fs::write(sibling.join("outside.gld"),"OUT\n").unwrap();
        let first=dir.join("first file.gld");fs::write(&first,"AAAA\n").unwrap();
        let second=dir.join("second file.gld");fs::write(&second,"BBBBB\n").unwrap();
        let link=dir.join("link to first.gld");symlink(&first,&link).unwrap();
        let dots=format!("{}/../sibling dir/outside.gld",dir.display());
        let p=t.0.join("gate.gld");fs::write(&p,source("selfhost/driver/project_binding.gld",r#"
fn copy(pool: &mut [u8], at: int, text: str) -> int {
for i in 0..len(text) { pool[at + i] = u8(str_byte_at(text, i)) }
return at + len(text) }
fn recorded(pool: &[u8], at: int, end: int, out: &mut [int]) -> int {
let name: &[u8] = pool
let mut record: [u8; 144] = [u8(0); 144]
let used = host_fstatat(bytes_as_str(name.slice(at, end)), &mut record, 0)
if used < 0 { return used }
out[0] = host_metadata_word(&record, 0)
out[1] = host_metadata_word(&record, 8)
out[2] = host_metadata_word(&record, 48)
return 0 }
fn descriptors(path: str) -> int {
let fd = host_open_dir(path)
if fd < 0 { return fd }
let mut raw: [u8; 4096] = [u8(0); 4096]
let data: &mut [u8] = &mut raw
let mut total = 0
let mut used = host_read_dir(fd, data)
while used > 0 {
let mut at = 0
while at < used {
let size = i64(data[at + 16]) + (i64(data[at + 17]) << 8)
if size < 24 { total = -1
used = 0
break }
total = total + 1
at = at + size }
used = host_read_dir(fd, data) }
if host_close(fd) < 0 { return -5 }
return total }
fn main() -> int {
let mut raw: [u8; 512] = [u8(0); 512]
let pool: &mut [u8] = &mut raw
let a_end = copy(pool, 0, host_arg_at(1))
let b_end = copy(pool, a_end, host_arg_at(2))
let l_end = copy(pool, b_end, host_arg_at(3))
let e_end = copy(pool, l_end, host_arg_at(4))
let used = copy(pool, e_end, host_arg_at(5))
let paths: &[u8] = pool
let text = paths.slice(0, used)
let mut a: [int; 3] = [0; 3]
assert(recorded(text, 0, a_end, &mut a) == 0)
let mut b: [int; 3] = [0; 3]
assert(recorded(text, a_end, b_end, &mut b) == 0)
let mut l: [int; 3] = [0; 3]
assert(recorded(text, b_end, l_end, &mut l) == 0)
let mut r: [int; 3] = [0; 3]
assert(recorded(text, e_end, used, &mut r) == 0)
let mut sraw: [u8; 256] = [u8(0); 256]
let scratch: &mut [u8] = &mut sraw
let mut table: [int; 16] = [0; 16]
let nodes: &mut [int] = &mut table
let mut sequence: [int; 2] = [0; 2]
let order: &mut [int] = &mut sequence
order[0] = 0
order[1] = 1
let before = descriptors("/proc/self/fd")
assert(before > 0)
for round in 0..16 {
nodes[2] = 0
nodes[3] = a_end
nodes[5] = a[2]
nodes[10] = a_end
nodes[11] = b_end - a_end
nodes[13] = b[2]
nodes[0] = a[0]
nodes[1] = a[1]
nodes[8] = b[0]
nodes[9] = b[1]
assert(project_bind_check(text, nodes, order, scratch) == 0)
assert(project_bind_check(text, nodes, order, scratch) == 0)
nodes[0] = a[0] + 1
assert(project_bind_check(text, nodes, order, scratch) == -116)
nodes[0] = a[0]
nodes[9] = b[1] + 1
assert(project_bind_check(text, nodes, order, scratch) == -116)
nodes[9] = b[1]
nodes[13] = b[2] + 1
assert(project_bind_check(text, nodes, order, scratch) == -116)
nodes[13] = b[2]
nodes[10] = b_end
nodes[11] = l_end - b_end
nodes[8] = l[0]
nodes[9] = l[1]
nodes[13] = l[2]
assert(project_bind_check(text, nodes, order, scratch) == -40)
nodes[10] = a_end
nodes[11] = b_end - a_end
nodes[8] = b[0]
nodes[9] = b[1]
nodes[13] = b[2]
nodes[10] = l_end
nodes[11] = e_end - l_end
assert(project_bind_check(text, nodes, order, scratch) == -18)
nodes[10] = used
assert(project_bind_check(text, nodes, order, scratch) == -22)
nodes[2] = e_end
nodes[3] = used - e_end
nodes[5] = r[2]
nodes[10] = e_end
nodes[11] = used - e_end
nodes[0] = r[0]
nodes[1] = r[1]
nodes[8] = r[0]
nodes[9] = r[1]
nodes[13] = r[2]
assert(project_bind_check(text, nodes, order, scratch) == 0)
nodes[2] = 0
nodes[3] = a_end
nodes[10] = a_end
nodes[11] = b_end - a_end
nodes[0] = a[0]
nodes[1] = a[1]
nodes[8] = b[0]
nodes[9] = b[1]
nodes[13] = b[2] }
assert(descriptors("/proc/self/fd") == before)
println("bound")
return 0 }
"#)).unwrap();
        for(i,bytes)in arts(&p).iter().enumerate(){let tool=t.0.join(format!("gate{i}"));exe(bytes,&tool);
            let mut c=crate::spawn::executable_command(Path::new(&tool));c.current_dir(&t.0).arg(&first).arg(&second).arg(&link).arg(&dots).arg("dir with space/first file.gld").env("SHOULD_NOT_REACH_CHILD","yes");
            let r=crate::spawn::output_command(&mut c,Path::new(&tool));ok(&r);assert_eq!(r.stdout,b"bound\n");assert!(r.stderr.is_empty());}
    }
    #[test]
    fn produced_driver_binaries_need_no_toolchain_in_path(){
        let t=Temp::new();let trap=t.0.join("trap bin");fs::create_dir(&trap).unwrap();let log=trap.join("invoked.log");
        for name in ["cargo","rustc","rustup","gcc","cc","g++","clang","ld","ld.lld","make","python","python3"]{
            let p=trap.join(name);fs::write(&p,format!("#!/bin/sh\nprintf '%s\\n' {name} >> '{}'\nexit 127\n",log.display())).unwrap();
            fs::set_permissions(&p,fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(fs::metadata(&p).unwrap().permissions().mode()&0o111,0o111);}
        // Positive control first: the trap really records, so an empty log means
        // "no helper was executed", not "the trap was inert".
        let mut probe=Command::new(trap.join("cargo"));run(&mut probe);assert_eq!(fs::read_to_string(&log).unwrap().trim(),"cargo");fs::remove_file(&log).unwrap();
        let entry=t.0.join("entry with space.gld");fs::write(&entry,"// root\n").unwrap();let input=child(&t);
        for(i,bytes)in tools().iter().enumerate(){let tool=t.0.join(format!("fresh{i}"));exe(bytes,&tool);
            // No PT_INTERP and no PT_DYNAMIC: the emitted image is static, so no
            // dynamic loader can pull a helper in either.
            let image=fs::read(&tool).unwrap();assert_eq!(&image[..4],b"\x7fELF");
            let phoff=u64::from_le_bytes(image[32..40].try_into().unwrap())as usize;
            for n in 0..u16::from_le_bytes(image[54..56].try_into().unwrap())as usize{let at=phoff+n*56;let kind=u32::from_le_bytes(image[at..at+4].try_into().unwrap());assert_ne!(kind,3,"PT_INTERP");assert_ne!(kind,2,"PT_DYNAMIC");}
            let p=paths(&t,&format!("fresh{i}"));
            let snap=paths(&t,&format!("fresh{i}-snapshot"));
            let mut snapshot=crate::spawn::executable_command(Path::new(&tool));
            snapshot.arg("snapshot").arg(&entry).args(&snap[..4]).env_clear().env("PATH",&trap);
            status(&crate::spawn::output_command(&mut snapshot,Path::new(&tool)),0,"driver status 0 phase 9 completed 3 cleanup 0 diagnostic 0 wait -1\n");
            let mut run_ready=crate::spawn::executable_command(Path::new(&tool));
            run_ready.arg("run-ready").arg(&entry).arg(&input).args(&p).args(["a b",""]).env_clear().env("PATH",&trap);
            status(&crate::spawn::output_command(&mut run_ready,Path::new(&tool)),37,"driver status 0 phase 9 completed 31 cleanup 0 diagnostic 0 wait 9472\n");
            assert_eq!(fs::read(&p[6]).unwrap().len(),81920);
            assert!(!log.exists(),"the produced binaries invoked a toolchain helper through PATH");
        }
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

    // R-B3 (docs §6.5): the budget ceiling set must live in exactly one place, and the
    // three paths that consume it must reach the same boundary decisions. Textual census
    // first (cheap, grep-proof), then two compiled probes so the agreement is measured
    // through the publication/heap chain and the driver/snapshot chain independently.
    #[test]
    fn budget_limits_are_declared_once_and_agree_across_paths() {
        const LIMITS: [i64; 4] = [4096, 1048576, 16777216, 65536];
        const INITIAL: [i64; 4] = [64, 65536, 262144, 4096];
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir = root.join("selfhost/driver");
        let mut carriers = Vec::new();
        let mut scanners = Vec::new();
        let mut quadruples = Vec::new();
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) != Some("gld") { continue; }
            let text = fs::read_to_string(&path).unwrap();
            let name = path.file_name().unwrap().to_str().unwrap().to_string();
            if text.contains("1048576") || text.contains("16777216") { carriers.push(name.clone()); }
            if text.contains("1..4096") || text.contains("1..PROJECT_BUDGET_ERRNO_MAX") { scanners.push(name.clone()); }
            if text.replace(' ', "").contains("4096,1048576,16777216,65536") { quadruples.push(name); }
        }
        assert_eq!(carriers, vec!["project_budget.gld".to_string()], "ceiling set escaped the Budget owner");
        assert_eq!(scanners, vec!["project_budget.gld".to_string()], "errno scan survived outside the Budget owner");
        // The owner may restate the set in its own fixtures; no consumer may.
        quadruples.retain(|f| f != "project_budget.gld");
        assert!(quadruples.is_empty(), "the four-lane literal was re-inlined into {quadruples:?}");
        // Census: no consumer keeps its own ceiling comparison any more.
        for file in ["project_heap.gld", "project_publication.gld", "project_driver_snapshot.gld"] {
            let text = fs::read_to_string(dir.join(file)).unwrap();
            assert!(!text.contains("> 4096") && !text.contains("<= 4096"), "{file} still compares against a limit");
        }
        let publication = source("selfhost/driver/project_publication.gld", r#"
fn main()->int{
let mut limits:[int;4]=[0;4]
let mut initial:[int;4]=[0;4]
assert(project_budget_fill_limits(&mut limits)==0)
assert(project_budget_fill_initial(&mut initial)==0)
for lane in 0..4{println(limits[lane])}
for lane in 0..4{println(initial[lane])}
println(if project_budget_within_limits(&limits){1}else{0})
println(if project_budget_policy(&initial,&limits){1}else{0})
let mut bad:[int;4]=[0;4]
for lane in 0..4{
for lane2 in 0..4{bad[lane2]=limits[lane2]}
bad[lane]=limits[lane]+1
println(if project_budget_policy(&bad,&bad){1}else{0})
println(if project_budget_lane_ok(lane,limits[lane]){1}else{0})
println(if project_budget_lane_ok(lane,bad[lane]){1}else{0})
}
println(if project_heap_attempt("",-1,0,1,1,1)==-22{1}else{0})
println(if project_heap_attempt("",-1,4097,1,1,1)==-22{1}else{0})
println(if project_publish_attempt("","","",1,1,16777217,1).status==-22{1}else{0})
println(if project_publish_attempt("","","",1,1048577,1,1).status==-22{1}else{0})
return 0}
"#);
        let driver = source("selfhost/driver/project_driver_snapshot.gld", r#"
fn main()->int{
let mut limits:[int;4]=[0;4]
let mut initial:[int;4]=[0;4]
assert(project_budget_fill_limits(&mut limits)==0)
assert(project_budget_fill_initial(&mut initial)==0)
for lane in 0..4{println(limits[lane])}
for lane in 0..4{println(initial[lane])}
println(if project_driver_policy(&initial,&limits){1}else{0})
let mut bad:[int;4]=[0;4]
for lane in 0..4{
for lane2 in 0..4{bad[lane2]=limits[lane2]}
bad[lane]=limits[lane]+1
println(if project_driver_policy(&bad,&bad){1}else{0})
println(if project_driver_policy(&initial,&bad){1}else{0})
}
println(if project_driver_retry(0-7,&initial,&limits){1}else{0})
println(if project_driver_retry(0-61,&initial,&limits){1}else{0})
println(if project_driver_retry(0-75,&initial,&limits){1}else{0})
return 0}
"#);
        for (name, body) in [("paths.gld", publication), ("driver_paths.gld", driver)] {
            for tier in [OptTier::O0, OptTier::O3] {
                let t = Temp::new();
                let p = t.0.join(name);
                fs::write(&p, body.clone()).unwrap();
                let a = golda::compile_file_with_options(&p, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None);
                let a = a.unwrap_or_else(|e| panic!("{name} {tier:?}: {e}"));
                let exe_path = t.0.join("probe");
                exe(&a.bytes, &exe_path);
                let r = run(&mut Command::new(&exe_path));
                ok(&r);
                let got: Vec<i64> = String::from_utf8_lossy(&r.stdout).lines().filter_map(|l| l.trim().parse().ok()).collect();
                // Expected stream, per probe: the ceiling set and the initial set come
                // from the Budget owner, then each path's own boundary verdicts.
                let mut expect: Vec<i64> = LIMITS.iter().copied().chain(INITIAL.iter().copied()).collect();
                if name == "paths.gld" {
                    expect.extend([1, 1]);                        // within_limits, policy at the exact ceiling
                    for _ in 0..4 { expect.extend([0, 1, 0]); }   // ceiling+1 refused, lane at ceiling accepted
                    expect.extend([1, 1, 1, 1]);                  // heap and publication attempts refuse early
                } else {
                    expect.push(1);                               // driver policy at the exact ceiling
                    for _ in 0..4 { expect.extend([0, 0]); }      // ceiling+1 refused as limits or as caps
                    expect.extend([1, 0, 0]);                     // -7 retryable, -61 and -75 terminal
                }
                assert_eq!(got, expect, "{name} at {tier:?} disagrees with the Budget owner");
            }
        }
    }

    // R-B4 (docs §6.5): the reified wait-status decode answers for every pinned code.
    // The oracle below is written independently of the Golda side: it restates what the
    // original four inline `for errno in 1..4096` scans produced, so the collapse from
    // four copies to one owner is checked against the old contract, not against itself.
    #[test]
    fn wait_status_decode_answers_match_the_pinned_errno_table() {
        const CODES: [i64; 21] = [0, 7, -7, 27, -27, 36, -36, 61, -61, 75, -75, 17, -17, 12, -12, 4095, -4095, 4096, -4096, 999999, -999999];
        let in_window = |c: i64| c != 0 && c.abs() < 4096;
        let status = |c: i64| if c == 0 { 0 } else if in_window(c) { c } else { -5 };
        let negative = |c: i64| if c == 0 { 0 } else if c < 0 && c > -4096 { c } else { -5 };
        let cleanup = |c: i64| if c < 0 && c > -4096 { c } else { 0 };
        let report = |c: i64| if in_window(c) { c } else { 0 };
        let retryable = |c: i64| if matches!(c, -7 | -27 | -36) { 1 } else { 0 };
        let mut body = String::from("fn probe(code:int)->int{\nprintln(project_budget_status(code))\nprintln(project_budget_negative_status(code))\nprintln(project_budget_cleanup(code))\nprintln(project_budget_report(code))\nlet mut capacity:[int;4]=[64,65536,262144,4096]\nlet mut limits:[int;4]=[0;4]\nassert(project_budget_fill_limits(&mut limits)==0)\nprintln(if project_budget_growth(code,&capacity,&limits)!=0{1}else{0})\nreturn 0}\nfn main()->int{\n");
        for code in CODES { body.push_str(&format!("probe({})\n", if code < 0 { format!("0 - {}", -code) } else { code.to_string() })); }
        body.push_str("return 0}\n");
        let t = Temp::new();
        let p = t.0.join("decode.gld");
        fs::write(&p, source("selfhost/driver/project_budget.gld", &body)).unwrap();
        for tier in [OptTier::O0, OptTier::O3] {
            let a = golda::compile_file_with_options(&p, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None).unwrap_or_else(|e| panic!("decode probe {tier:?}: {e}"));
            let exe_path = t.0.join(format!("decode_{tier:?}"));
            exe(&a.bytes, &exe_path);
            let r = run(&mut Command::new(&exe_path));
            ok(&r);
            let got: Vec<i64> = String::from_utf8_lossy(&r.stdout).lines().filter_map(|l| l.trim().parse().ok()).collect();
            let expect: Vec<i64> = CODES.iter().flat_map(|&c| [status(c), negative(c), cleanup(c), report(c), retryable(c)]).collect();
            assert_eq!(got.len(), expect.len(), "{tier:?}: probe printed {} values, expected {}", got.len(), expect.len());
            for (i, (g, e)) in got.iter().zip(expect.iter()).enumerate() {
                assert_eq!(g, e, "{tier:?}: pinned code {} field {} (code index {})", CODES[i / 5], i % 5, i / 5);
            }
            // -61 and -75 are terminal on every shape: no capacity growth can answer them.
            for code in [-61, -75, -12, -17, -22] {
                let index = CODES.iter().position(|&c| c == code);
                if let Some(i) = index { assert_eq!(got[i * 5 + 4], 0, "{code} must not be retryable"); }
            }
        }
    }

    // §6.5 R-B1. Colour is word 7 of an 8-word record, so nodes 32, 63 and 64 sit exactly where a
    // colour write could land in a neighbour's `device` field (§0c), and 64/65 are where the first
    // bitmap word boundary will fall once colour leaves the record (§1.1). Agreement is asserted as
    // byte identity: every module carries unique content, so one aliased byte anywhere in the bundle
    // or the map changes a compared byte. Must be diagnosed, never corrupt.
    #[test]
    fn colour_and_node_capacity_agree_at_the_record_boundaries() {
        for count in [33usize, 64, 65] {
            let t=Temp::new();let entry=t.0.join("entry.gld");let mut root=String::new();let mut expected=Vec::new();let mut originals=Vec::new();
            for i in 0..count {let p=t.0.join(format!("leaf{i}.gld"));let s=format!("// {} module{i}\n", "x".repeat(37));fs::write(&p,&s).unwrap();root+=&format!("import \"leaf{i}.gld\"\n");expected.extend(s.as_bytes());expected.push(10);originals.push((p,s));}
            root+="// root\n";expected.extend("\n\n".repeat(count).as_bytes());expected.extend(b"// root\n\n");fs::write(&entry,&root).unwrap();
            for (i,bytes) in tools().iter().enumerate() {
                let tool=t.0.join(format!("driver{i}"));exe(bytes,&tool);let p=paths(&t,&format!("r1-{count}-{i}"));
                let r=snapshot(&tool,&entry,&p);
                status(&r,0,"driver status 0 phase 9 completed 3 cleanup 0 diagnostic 0 wait -1\n");
                assert_eq!(fs::read(&p[1]).unwrap(),expected,"{count} nodes, artifact {i}: bundle bytes");
                let (size,records)=read_map(&p[3]);
                assert_eq!(size,expected.len());
                assert_eq!(records.len(),count+1,"{count} nodes: map must carry every node once");
                for (j,(id,path,src)) in records[..count].iter().enumerate() {
                    assert_eq!(*id,j+1,"{count} nodes: id order at slot {j}");
                    assert_eq!(path,originals[j].0.as_os_str().as_encoded_bytes());
                    assert_eq!(src,originals[j].1.as_bytes(),"{count} nodes: source of node {} corrupted",j+1);
                }
                assert_eq!(records[count],(0,entry.as_os_str().as_encoded_bytes().to_vec(),root.as_bytes().to_vec()));
                assert!(!p[0].exists()&&!p[2].exists());
            }
        }
    }

}

#[path = "support/spawn.rs"]
mod spawn;
