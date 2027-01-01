#![forbid(unsafe_code)]
//! Temporary B0 PE structural/native-Windows gate. PE export is NOT native proof.
use golda::{ast::{OptTier, TargetOs}, cpu::CpuFeatures};
use std::{fs, path::{Path, PathBuf}, sync::OnceLock};
const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];
const LIB: &str = include_str!("../runtime/host/try_owned_buffer.gld");
#[path = "support/windows_pe.rs"]
mod windows_pe;
use windows_pe::*;
struct Image { name:String, path:PathBuf, exit:i32, stdout:&'static [u8] }
fn images() -> &'static Vec<Image> {
    static IMAGES: OnceLock<Vec<Image>> = OnceLock::new();
    IMAGES.get_or_init(|| {
        let root=Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir=root.join("tmp_bench/windows_memory/images"); fs::create_dir_all(&dir).unwrap();
        let mut out=Vec::new();
        let rollback=format!(r#"{LIB}
fn main()->int{{let mut status:[int;1]=[0]
let first=owned_try_alloc(black_box(3),&mut status)
assert(status[0]==0)
buf_write(first,2,97)
let old=owned_try_resize(first,black_box(8),&mut status)
assert(status[0]==-5 and buf_len(old)==3 and buf_read(old,2,0)==97)
free_buf(old)
return 0}}"#);
        let refused=format!(r#"{LIB}
fn main()->int{{let mut status:[int;1]=[0]
let empty=owned_try_alloc(black_box(3),&mut status)
assert(status[0]==-12 and buf_len(empty)==0)
free_buf(empty)
return 0}}"#);
        let short=format!(r#"{LIB}
fn main()->int{{let mut status:[int;1]=[0]
let empty=empty_buf()
let next=owned_try_resize(empty,black_box(3),(&mut status).slice(0,0))
free_buf(next)
return 0}}"#);
        let raw="fn main()->int{let b=alloc_buf(black_box(3))\nfree_buf(b)\nreturn 0}";
        for (tier_index,tier) in TIERS.into_iter().enumerate() {
            let probe=golda::compile_file_with_options(&root.join("selfhost/r1/windows/memory_probe.gld"),TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).unwrap();
            for case in ["success","allocation_refused","rollback","rollback_fatal","free_fatal","short_status","raw_alloc_fatal"] {
                let generated;
                let artifact=if case=="success" { &probe } else {
                    generated=golda::compile_source_with_options(match case {"allocation_refused"=>&refused,"rollback"|"rollback_fatal"=>&rollback,"short_status"=>&short,_=>raw},TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).unwrap();
                    &generated
                };
                for diagnostic in [false,true] {
                    let mut bytes=if diagnostic { golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&artifact.program,TargetOs::WindowsX86_64,&CpuFeatures::baseline(),false,true).unwrap() } else { artifact.bytes.clone() };
                    let exit=match case {
                        "allocation_refused"=>{refuse_owned_call(&mut bytes,"allocate");0},
                        "rollback"=>{refuse_owned_call(&mut bytes,"resize_old");0},
                        "rollback_fatal"=>{refuse_owned_call(&mut bytes,"resize_old");refuse_owned_call(&mut bytes,"resize_rollback");103},
                        "free_fatal"=>{refuse_owned_call(&mut bytes,"free");103},
                        "short_status"=>102,
                        "raw_alloc_fatal"=>{refuse_owned_call(&mut bytes,"allocate");103},
                        _=>0,
                    };
                    let name=format!("{case}-O{tier_index}-{}",if diagnostic{"diagnostic"}else{"normal"});
                    let path=dir.join(format!("{name}.exe")); fs::write(&path,&bytes).unwrap();
                    out.push(Image{name,path,exit,stdout:if case=="success"{b"windows memory probe ok\n"}else{b""}});
                }
            }
        }
        let records=out.iter().map(|r|format!(r#"{{"name":"{}","file":"{}.exe","exit":{},"stdout":"{}"}}"#,r.name,r.name,r.exit,String::from_utf8_lossy(r.stdout).replace('\n',"\\n"))).collect::<Vec<_>>().join(",\n");
        fs::write(dir.join("manifest.json"),format!(r#"{{"schema":"golda.windows-memory.images.v1","native_windows_host":{},"records":[{}]}}"#,cfg!(all(target_os="windows",target_arch="x86_64")),records)).unwrap();
        out
    })
}

#[test]
fn windows_memory_pe_layout_and_import_relocations_are_independent_of_payload() {
    for image in images() {
        let b=fs::read(&image.path).unwrap(); assert_eq!(&b[..2],b"MZ");
        let pe=u32_at(&b,0x3c); assert_eq!(&b[pe..pe+4],b"PE\0\0");
        assert_eq!(u16_at(&b,pe+4),0x8664); assert_eq!(u16_at(&b,pe+24),0x20b);
        let names=imports(&b).into_iter().map(|(n,_)|n).collect::<Vec<_>>();
        assert_eq!(names,["GetStdHandle","WriteFile","ReadFile","ExitProcess","QueryPerformanceCounter","CreateFileA","CloseHandle","VirtualAlloc","VirtualFree","GetLastError","MultiByteToWideChar","CreateFileW","GetCommandLineW","GetEnvironmentStringsW","FreeEnvironmentStringsW","WideCharToMultiByte","GetFileType","GetFileInformationByHandle","SetFilePointerEx","SetFileInformationByHandle","CreateDirectoryW","DeleteFileW","RemoveDirectoryW","MoveFileExW","GetFileInformationByHandleEx","WaitForSingleObject","GetExitCodeProcess","CreateProcessW","WaitForMultipleObjects","FindFirstFileW","FindNextFileW","FindClose","DuplicateHandle","lstrcmpiW"]);
        assert_eq!(stack_sizes(&b),(0x200000,0x200000),"committed stack must cover the reservation");
        let (_,raw,_)=section(&b,b".rdata");
        assert!(b[raw..raw+1024].windows(13).any(|x|x==b"VirtualAlloc\0"));
        assert_eq!(image.exit,if image.name.starts_with("short_status"){102}else if image.name.contains("fatal"){103}else{0});
    }
    assert_eq!(images().len(),56);
}
#[test]
fn windows_memory_preserves_linear_guards_and_does_not_unlock_linux_io() {
    for tier in TIERS {
        for bad in [
            "let b=alloc_buf(3)\nlet next=try_resize_buf(b,8,&mut status)\nlet stale=buf_len(b)\nfree_buf(next)\nreturn stale",
            "let b=alloc_buf(3)\nlet view:&[int]=slice_from_buf(b,3)\nlet next=try_resize_buf(b,8,&mut status)\nfree_buf(next)\nreturn slice_sum(view)",
        ] {let src=format!("fn main()->int{{let mut status:[int;1]=[0]\n{bad}}}");assert!(golda::compile_source_with_options(&src,TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).is_err());}
        let root=Path::new(env!("CARGO_MANIFEST_DIR"));
        for p in ["runtime/host/copy_probe.gld","selfhost/driver/project_driver.gld"] {assert!(golda::compile_file_with_options(&root.join(p),TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).err().unwrap().contains("E0902"));}
    }
}
#[cfg(all(target_os="windows",target_arch="x86_64"))]
#[test]
fn native_windows_executes_all_memory_images() {
    for image in images() {
        let result=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&image.path))), std::path::Path::new(&(&image.path))).unwrap();
        assert_eq!(result.status.code(),Some(image.exit),"{}: {:?} {:?}",image.name,result.stdout,result.stderr);
        assert_eq!(result.stdout,image.stdout,"{}",image.name);
        assert!(result.stderr.is_empty(),"{}: {:?}",image.name,result.stderr);
        println!("WINDOWS_NATIVE_PASS {}",image.name);
    }
}

#[path = "support/spawn.rs"]
mod spawn;
