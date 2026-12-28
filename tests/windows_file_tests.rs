#![forbid(unsafe_code)]
//! B0 independent PE/native gate. CPU/API-shim faults are NOT native evidence.
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};
use std::{fs,path::{Path,PathBuf},sync::OnceLock};
#[path="support/windows_pe.rs"] mod windows_pe;
use windows_pe::*;
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
struct Image {name:String,path:PathBuf,case:String,native:bool,exit:i32,stdout:&'static [u8]}
fn source(body:&str)->String {format!("fn main()->int{{{body}\nreturn 0}}")}
fn images()->&'static Vec<Image>{
    static IMAGES:OnceLock<Vec<Image>>=OnceLock::new();
    IMAGES.get_or_init(||{
        let root=Path::new(env!("CARGO_MANIFEST_DIR"));let dir=root.join("tmp_bench/windows_file/images");fs::create_dir_all(&dir).unwrap();
        let mut cases:Vec<(&str,String,bool,i32)>=vec![
            ("roundtrip",String::new(),true,0),
            ("bounds",source(r#"let mut data:[u8;3]=[u8(71);3]
assert(host_open(black_box(""),0)==-22)
assert(host_open(black_box("a\0b"),0)==-22)
assert(host_open(black_box("valid"),-1)==-22)
assert(host_open(black_box("valid"),2)==-22)
assert(host_open(black_box("valid"),4294967296)==-22)
let invalid:[u8;2]=[u8(192),u8(128)]
assert(host_open(bytes_as_str(&invalid),0)==-84)
assert(host_read(-1,&mut data,0,0)==-9)
assert(host_write(256,&data,0,0)==-9)
assert(host_write(3,&data,0,1)==-9)
assert(host_read(3,&mut data,0,0)==0)
assert(host_read(0,&mut data,-1,1)==-22)
assert(host_write(1,&data,0,-1)==-22)
assert(host_read(0,&mut data,2,2)==-22)
assert(host_write(1,&data,9223372036854775807,1)==-22)
assert(host_write(1,&data,3,0)==0)
assert(data[0]==71 and data[2]==71)
assert(host_open("missing-parent/file",0)==-2)"#),true,0),
            ("slots",source(r#"let mut fds:[int;253]=[0;253]
for i in 0..253 {let fd=host_open("slots.bin",1)
assert(fd==i+3)
fds[i]=fd}
assert(host_open("must-not-create.bin",1)==-24)
for i in 0..253 {assert(host_close(fds[i])==0)}
for i in 0..32 {let fd=host_open("slots.bin",0)
assert(fd==3)
assert(host_close(fd)==0)}"#),true,0),
            ("chunks",source(r#"let data:[u8;1024]=[u8(90);1024]
let fd=host_create_new("chunks.bin")
assert(fd==3)
for i in 0..129 {assert(host_write(fd,&data,0,1024)==1024)}
assert(host_close(fd)==0)
let input=host_open("chunks.bin",0)
let mut out:[u8;1024]=[u8(71);1024]
for i in 0..129 {assert(host_read(input,&mut out,0,1024)==1024)
assert(out[0]==90 and out[1023]==90)}
assert(host_read(input,&mut out,0,1)==0)
assert(host_close(input)==0)"#),true,0),
            ("stdin",source(r#"let mut data:[u8;6]=[u8(71);6]
assert(host_read(0,&mut data,1,4)==4)
assert(data[0]==71 and data[1]==0 and data[2]==255 and data[3]==13 and data[4]==10 and data[5]==71)
assert(host_read(0,&mut data,0,1)==0)
assert(host_write(1,&data,1,4)==4)
assert(host_write(2,&data,1,4)==4)"#),true,0),
            ("alloc_refused",source("assert(host_open(\"fault.bin\",1)==-12)"),false,0),
            ("convert_failed",source("assert(host_open(\"fault.bin\",1)==-84)"),false,0),
            ("convert_mismatch",source("assert(host_open(\"fault.bin\",1)==-84)"),false,0),
            ("path_too_long",source("assert(host_open(\"fault.bin\",1)==-36)"),false,0),
            ("create_denied",source("assert(host_open(\"fault.bin\",1)==-13)"),false,0),
            ("cleanup_fatal",source("let fd=host_open(\"fault.bin\",1)\nreturn fd"),false,103),
            ("close_failed",source("let fd=host_open(\"fault.bin\",1)\nassert(fd==3)\nassert(host_close(fd)==-5)\nassert(host_close(fd)==-9)"),false,0),
            ("write_failed",source("let data:[u8;1]=[u8(90)]\nassert(host_write(1,&data,0,1)==-28)"),false,0),
            ("write_overreported",source("let data:[u8;1]=[u8(90)]\nassert(host_write(1,&data,0,1)==-5)"),false,0),
            ("read_failed",source("let mut data:[u8;3]=[u8(71);3]\nassert(host_read(0,&mut data,1,1)==-125)\nassert(data[0]==71 and data[2]==71)"),false,0),
            ("read_broken_pipe",source("let mut data:[u8;1]=[u8(71)]\nassert(host_read(0,&mut data,0,1)==0)"),false,0),
            ("read_eof",source("let mut data:[u8;1]=[u8(71)]\nassert(host_read(0,&mut data,0,1)==0)"),false,0),
            ("partial",String::new(),false,0),
            ("write_zero",String::new(),false,0),
            ("cap",source("let mut data:[u8;65537]=[u8(71);65537]\nassert(host_write(1,&data,0,65537)==65536)\nassert(host_read(0,&mut data,0,65537)==65536)\nassert(data[65536]==71)"),false,0),
        ];
        // Exercise Golda wrappers in the fault images too, using the same source.
        let lib=fs::read_to_string(root.join("runtime/host/windows_file.gld")).unwrap().replace("import \"utf8.gld\"",include_str!("../runtime/host/utf8.gld"));
        for (case,src,_,_) in &mut cases {
            if *case=="bounds" {
                *src=src.replace("\nreturn 0}",&format!("\nassert(host_open(black_box(\"{}\"),0)==-36)\nassert(host_open(black_box(\"{}\"),0)==-36)\nreturn 0}}", "x".repeat(32767), "x".repeat(131069)));
            }
            if *case=="bounds" {
                // Keep the full checks while identifying the first failing one
                // in native and shim executions (no stderr in PE diagnostics).
                let mut id=30;
                *src=src.lines().map(|line| {
                    if let Some(expr)=line.strip_prefix("assert(").and_then(|s|s.strip_suffix(')')) {
                        let out=format!("if not ({expr}) {{ return {id} }}"); id+=1; out
                    } else {line.to_string()}
                }).collect::<Vec<_>>().join("\n");
            }
            if *case=="partial" {*src=format!("{lib}\n{}",source("let data:[u8;5]=[u8(90);5]\nassert(windows_write_all(1,&data,0,5).unwrap_or(-1)==5)"));}
            if *case=="write_zero" {*src=format!("{lib}\n{}",source("let data:[u8;1]=[u8(90)]\nassert(windows_write_all(1,&data,0,1).is_err())"));}
        }
        let mut out=Vec::new();
        for (index,tier) in TIERS.into_iter().enumerate(){
            for (case,src,native,exit) in &cases {
                let artifact=if *case=="roundtrip" {golda::compile_file_with_options(&root.join("selfhost/r1/windows/file_probe.gld"),TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).unwrap()}
                else {golda::compile_source_with_options(src,TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{case} {tier:?}: {e:?}"))};
                for diagnostic in [false,true]{
                    let bytes=if diagnostic {golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&artifact.program,TargetOs::WindowsX86_64,&CpuFeatures::baseline(),false,true).unwrap()}else{artifact.bytes.clone()};
                    let name=format!("{case}-O{index}-{}",if diagnostic{"diagnostic"}else{"normal"});let path=dir.join(format!("{name}.exe"));fs::write(&path,&bytes).unwrap();
                    out.push(Image{name,path,case:case.to_string(),native:*native,exit:*exit,stdout:if *case=="roundtrip" {b"windows file probe ok\n"}else{b""}});
                }
            }
        }
        let records=out.iter().map(|r|format!(r#"{{"name":"{}","case":"{}","file":"{}.exe","exit":{},"native":{},"stdout":"{}"}}"#,r.name,r.case,r.name,r.exit,r.native,String::from_utf8_lossy(r.stdout).replace('\n',"\\n"))).collect::<Vec<_>>().join(",\n");
        fs::write(dir.join("manifest.json"),format!(r#"{{"schema":"golda.windows-file.images.v1","native_windows_host":{},"records":[{}]}}"#,cfg!(all(target_os="windows",target_arch="x86_64")),records)).unwrap();
        out
    })
}
#[test]
fn windows_file_images_use_checked_pe_import_and_bss_relocations(){
    for image in images(){let b=fs::read(&image.path).unwrap();let names=imports(&b);assert_eq!(names.len(),KERNEL32_IMPORT_COUNT);assert!(names.iter().any(|(n,_)|n=="CreateFileW"));
        let (text_rva,text_at,text_size)=section(&b,b".text");let (bss,_,_)=section(&b,b".data");
        let mut table_refs=0;
        for at in text_at..text_at+text_size-7 {
            if (b[at]==0x48 || b[at]==0x4c) && b[at+1]==0x8d && b[at+2]&0xc7==5 {
                let disp=i32::from_le_bytes(b[at+3..at+7].try_into().unwrap()) as i64;
                if text_rva as i64+(at-text_at+7) as i64+disp==bss as i64+0x200 {table_refs+=1;}
            }
        }
        if ["roundtrip","slots","chunks","close_failed"].contains(&image.case.as_str()){assert!(table_refs>=2,"{}",image.name);}
    }
    assert_eq!(images().len(),160);assert_eq!(images().iter().filter(|i|i.native).count(),40);
}
#[test]
fn windows_file_keeps_type_init_purity_and_unsupported_target_seals(){
    for tier in TIERS{
        for bad in ["let mut data:[u8;2]\nreturn host_read(0,&mut data,0,2)","let data:[u8;2]=[u8(0);2]\nreturn host_read(0,&data,0,2)","let mut data:[int;2]=[0;2]\nreturn host_read(0,&mut data,0,2)"]{assert!(golda::compile_source_with_options(&source(bad),TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).is_err());}
        for expr in ["host_read_byte(0)","host_write_byte(1,90)"]{let error=golda::compile_source_with_options(&source(&format!("return {expr}")),TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).err().unwrap();assert_eq!(error.code,"E0902","{expr}: {error:?}");}
        for target in [TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{let e=golda::compile_source_with_options(&source("return host_create_new(\"a\")"),target,CpuFeatures::baseline(),tier,None).err().unwrap();assert_eq!(e.code,"E0902");}
    }
}
#[cfg(all(target_os="windows",target_arch="x86_64"))]
#[test]
fn native_windows_executes_file_images_and_checks_os_artifacts(){
    use std::{io::Write,process::{Command,Stdio}};
    for image in images().iter().filter(|i|i.native){
        let dir=image.path.parent().unwrap().join(&image.name);if dir.exists(){fs::remove_dir_all(&dir).unwrap();}fs::create_dir_all(&dir).unwrap();
        let mut child=crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&image.path))).current_dir(&dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()), std::path::Path::new(&(&image.path))).unwrap();
        if image.case=="stdin"{child.stdin.take().unwrap().write_all(&[0,255,13,10]).unwrap();}else{drop(child.stdin.take());}
        let result=child.wait_with_output().unwrap();assert_eq!(result.status.code(),Some(image.exit),"{} {:?}",image.name,result.stderr);
        let expected=if image.case=="stdin"{&[0u8,255,13,10][..]}else{image.stdout};assert_eq!(result.stdout,expected,"{}",image.name);
        assert_eq!(result.stderr,if image.case=="stdin"{expected}else{&[][..]},"{}",image.name);
        if image.case=="roundtrip"{assert_eq!(fs::read(dir.join("данные 😀 space.bin")).unwrap(),[0,90,255,13,10]);}
        if image.case=="chunks"{assert_eq!(fs::read(dir.join("chunks.bin")).unwrap(),vec![90;129*1024]);}
        assert!(!dir.join("must-not-create.bin").exists());
        println!("WINDOWS_FILE_NATIVE_PASS {}",image.name);
    }
}

#[path = "support/spawn.rs"]
mod spawn;
