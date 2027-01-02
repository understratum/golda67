#![forbid(unsafe_code)]
//! Temporary B0 native harness; diagnostics themselves are rendered by Golda.
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native {
    use super::*;
    use std::{fs,path::{Path,PathBuf},process::{Command,Output},os::unix::{fs::PermissionsExt,ffi::OsStringExt},sync::{OnceLock,atomic::{AtomicUsize,Ordering}}};
    static NEXT:AtomicUsize=AtomicUsize::new(0);
    struct Temp(PathBuf);impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("golda_diagnostic_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));fs::create_dir_all(&p).unwrap();Self(p)}}impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn exe(bytes:&[u8],p:&Path){fs::write(p,bytes).unwrap();fs::set_permissions(p,fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(cmd:&mut Command)->Output{
        let path = cmd.get_program().to_os_string();
        crate::spawn::try_output_command(cmd, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{error}"))
    }
    fn ok(r:&Output){assert_eq!(r.status.code(),Some(0),"{} {}",String::from_utf8_lossy(&r.stdout),String::from_utf8_lossy(&r.stderr));}
    fn modes(path:&Path)->Vec<Vec<u8>>{let mut out=Vec::new();for tier in TIERS{let a=golda::compile_file_with_options(path,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();out.push(a.bytes);out.push(golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&a.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,true).unwrap());}out}
    fn tools()->&'static Vec<Vec<u8>>{static TOOLS:OnceLock<Vec<Vec<u8>>>=OnceLock::new();TOOLS.get_or_init(||modes(&Path::new(env!("CARGO_MANIFEST_DIR")).join("selfhost/driver/project_bundle_diagnostic.gld")))}
    fn escaped(path:&Path)->String{use std::os::unix::ffi::OsStrExt;let mut out=String::from("\"");for &b in path.as_os_str().as_bytes(){if (32..=126).contains(&b)&&b!=b'"'&&b!=b'\\'{out.push(char::from(b));}else{out+=&format!("\\x{b:02x}");}}out.push('"');out}
    fn wrapper(body:&str)->String{format!("import \"{}/selfhost/driver/project_source_diagnostic.gld\"\n{body}",env!("CARGO_MANIFEST_DIR"))}

    #[test]
    fn dependency_failure_keeps_parent_anchor_and_escapes_arbitrary_byte_paths(){
        let t=Temp::new();let root=t.0.join(std::ffi::OsString::from_vec(vec![255,b'\n',b'"',b'\\',b' ',b'x']));let text="// π\r\nimport \"missing module.gld\";\n";fs::write(&root,text).unwrap();let byte="// π\r\n".len();let candidate=t.0.join("missing module.gld");let expected=format!("project load error -2\nimport anchor {}:2:1 byte {byte} (byte columns)\ncandidate {}\n",escaped(&root),escaped(&candidate));
        for(i,bytes)in tools().iter().enumerate(){let tool=t.0.join(format!("tool{i}"));exe(bytes,&tool);let r=run(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&root));assert_eq!(r.status.code(),Some(1));assert!(r.stdout.is_empty());assert_eq!(r.stderr,expected.as_bytes());let missing=t.0.join("entry absent");let r=run(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&missing));assert_eq!(r.status.code(),Some(1));assert_eq!(r.stderr,format!("project load error -2\nentry {}\n",escaped(&missing)).as_bytes());}
    }

    #[test]
    fn scan_anchor_is_not_mislabeled_exact_error_and_diagnostic_write_errors_are_visible(){
        let t=Temp::new();let root=t.0.join("root.gld");fs::write(&root,"// scanner failure\n/* unterminated").unwrap();
        for(i,bytes)in tools().iter().enumerate(){let tool=t.0.join(format!("tool{i}"));exe(bytes,&tool);let r=run(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&root));assert_eq!(r.status.code(),Some(1));assert!(r.stdout.is_empty());assert_eq!(r.stderr,format!("project load error -22\nscan anchor {}:1:1 byte 0 (byte columns)\n",escaped(&root)).as_bytes());let r=run(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&root).stderr(fs::OpenOptions::new().write(true).open("/dev/full").unwrap()));assert_eq!(r.status.code(),Some(74));assert!(r.stdout.is_empty());assert_eq!(run(&mut crate::spawn::executable_command(std::path::Path::new(&(&tool)))).status.code(),Some(64));}
    }

    #[test]
    fn mapped_renderer_uses_real_compiler_span_from_bundle_and_original_snapshot(){
        let t=Temp::new();let root=t.0.join("root.gld");let child=t.0.join("ошибка.gld");let child_source="// π\r\nfn broken()->int{return no_such_name}\n";fs::write(&child,child_source).unwrap();fs::write(&root,"import \"ошибка.gld\";\nfn main()->int{return broken()}\n").unwrap();
        // Hand-composed fixture bundle (not the production mapper), compiled by
        // temporary B0 only to obtain an actual frontend diagnostic byte span.
        let bundle=format!("{child_source}\n\n\nfn main()->int{{return broken()}}\n\n");let error=golda::compile_source_with_options(&bundle,TargetOs::LinuxX86_64,CpuFeatures::baseline(),OptTier::O0,None).err().unwrap();let start=error.span.start as usize;let end=error.span.end as usize;assert!(start<end&&end<=child_source.len());assert!(bundle[start..end].contains("no_such_name"));
        let offset=child_source.find("no_such_name").unwrap();assert_eq!(start,offset);let line=2;let column=child_source[..start].rsplit('\n').next().unwrap().len()+1;
        let body=format!(r#"
fn main()->int{{
let mut paths:[u8;4096]=[u8(0);4096]
let mut sources:[u8;4096]=[u8(0);4096]
let mut nodes:[int;128]=[0;128]
let mut state:[int;8]=[0;8]
let mut stack:[int;32]=[0;32]
let mut order:[int;16]=[0;16]
let mut grey:[int;1]=[0;1]
let mut black:[int;1]=[0;1]
let mut scratch:[u8;4096]=[u8(0);4096]
match project_graph(host_arg_at(1),&mut paths,&mut sources,&mut nodes,&mut state,&mut stack,&mut order,&mut grey,&mut black,&mut scratch){{
Err(code)=>{{return 1}},Ok(count)=>{{
assert(state[4]==0 and state[5]==-1 and state[6]==0 and state[7]==0)
match project_render_span(1,&paths,&sources,(&nodes).slice(0,count*8),(&order).slice(0,count),{start},{end}){{Err(code)=>{{return 74}},Ok(written)=>{{return 0}},}}
}},}}
}}
"#);
        let input=t.0.join("render.gld");fs::write(&input,wrapper(&body)).unwrap();for(i,bytes)in modes(&input).iter().enumerate(){let tool=t.0.join(format!("renderer{i}"));exe(bytes,&tool);let r=run(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&root));ok(&r);assert_eq!(r.stdout,format!("source {}:{line}:{column} byte {start}..{end} (byte columns)\n",escaped(&child)).as_bytes());assert!(r.stderr.is_empty());let r=run(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&root).stdout(fs::OpenOptions::new().write(true).open("/dev/full").unwrap()));assert_eq!(r.status.code(),Some(74));}
    }

    #[test]
    fn malformed_context_and_synthetic_spans_fail_before_any_diagnostic_output(){
        let t=Temp::new();let path=t.0.join("invalid.gld");
        let common="fn main()->int{let paths:[u8;1]=[u8(120)]\nlet sources:[u8;1]=[u8(65)]\nlet nodes:[int;8]=[1,1,0,1,0,1,0,2]\nlet order:[int;1]=[0]\nlet scratch:[u8;1]=[u8(0)]\n";
        let bodies=[
            "let state:[int;8]=[1,0,0,0,4,99,0,0]\nassert(project_render_load_error(1,\"x\",&paths,&sources,&nodes,&state,&scratch,-2).is_err())",
            "let state:[int;8]=[1,0,0,0,2,0,2,0]\nassert(project_render_load_error(1,\"x\",&paths,&sources,&nodes,&state,&scratch,-22).is_err())",
            "assert(project_render_span(1,&paths,&sources,&nodes,&order,1,2).is_err())",
        ];
        for(case,body)in bodies.iter().enumerate(){fs::write(&path,wrapper(&format!("{common}{body}\nreturn 0}}"))).unwrap();for(i,bytes)in modes(&path).iter().enumerate(){let tool=t.0.join(format!("invalid{case}_{i}"));exe(bytes,&tool);let r=run(&mut crate::spawn::executable_command(std::path::Path::new(&(tool))));ok(&r);assert!(r.stdout.is_empty()&&r.stderr.is_empty());}}
    }

    #[test]
    fn success_preserves_bundle_bytes_and_checked_number_format_handles_minimum_int(){
        let t=Temp::new();let root=t.0.join("root");fs::write(&root,"fn main()->int{return 0}").unwrap();for(i,bytes)in tools().iter().enumerate(){let tool=t.0.join(format!("success{i}"));exe(bytes,&tool);let r=run(crate::spawn::executable_command(std::path::Path::new(&(tool))).arg(&root));ok(&r);assert_eq!(r.stdout,b"fn main()->int{return 0}\n");assert!(r.stderr.is_empty());}
        let path=t.0.join("numbers.gld");fs::write(&path,wrapper("fn main()->int{assert(project_diag_number(1,0x8000000000000000).is_ok())\nassert(project_diag_text(1,\"|\").is_ok())\nassert(project_diag_number(1,9223372036854775807).is_ok())\nassert(project_diag_number(-1,0).is_err())\nreturn 0}")).unwrap();for(i,bytes)in modes(&path).iter().enumerate(){let tool=t.0.join(format!("numbers{i}"));exe(bytes,&tool);let r=run(&mut crate::spawn::executable_command(std::path::Path::new(&(tool))));ok(&r);assert_eq!(r.stdout,b"-9223372036854775808|9223372036854775807");}
    }
}

#[path = "support/spawn.rs"]
mod spawn;
