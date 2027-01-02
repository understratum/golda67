#![forbid(unsafe_code)]
//! Temporary B0 harness for the independently running Golda project loader.
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};
use std::path::Path;
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
const SCAN:&str=include_str!("../selfhost/driver/project_scan.gld");
fn compile(source:&str,tier:OptTier)->golda::BuildArtifact{golda::compile_source_with_options(source,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap()}
fn quote(text:&str)->String{format!("\"{}\"",text.replace('\\',"\\\\").replace('"',"\\\"").replace('\n',"\\n").replace('\r',"\\r").replace('\t',"\\t"))}

#[test]
fn scanner_and_host_target_boundaries_remain_explicit(){
    for tier in TIERS {
        let source=format!("{SCAN}\nfn main()->int{{return 0}}");
        let windows=golda::compile_source_with_options(&source,TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).unwrap();assert_eq!(&windows.bytes[..2],b"MZ");
        for target in [TargetOs::WindowsX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {
            let error=golda::compile_file_with_options(&Path::new(env!("CARGO_MANIFEST_DIR")).join("selfhost/driver/project_bundle.gld"),target,CpuFeatures::baseline(),tier,None).err().unwrap();assert!(error.contains("E0902"),"{error}");
        }
    }
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native {
    use super::*;
    use std::{fs,os::unix::{fs::{PermissionsExt,symlink,MetadataExt},ffi::OsStringExt},path::PathBuf,process::{Command,Output,Stdio},sync::{OnceLock,atomic::{AtomicU64,Ordering}}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("golda_project_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));fs::create_dir_all(&p).unwrap();Self(p)}}impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn exe(bytes:&[u8],p:&Path){fs::write(p,bytes).unwrap();fs::set_permissions(p,fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(cmd:&mut Command)->Output{
        let path = cmd.get_program().to_os_string();
        crate::spawn::try_output_command(cmd, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{error}"))
    }
    fn ok(r:&Output){assert_eq!(r.status.code(),Some(0),"stdout={:?} stderr={}",r.stdout,String::from_utf8_lossy(&r.stderr));}
    struct Tool{normal:Vec<u8>,diagnostic:Vec<u8>}
    fn tools()->&'static Vec<Tool>{static TOOLS:OnceLock<Vec<Tool>>=OnceLock::new();TOOLS.get_or_init(||TIERS.iter().map(|&tier|{let art=golda::compile_file_with_options(&Path::new(env!("CARGO_MANIFEST_DIR")).join("selfhost/driver/project_bundle.gld"),TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();let diagnostic=golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,true).unwrap();Tool{normal:art.bytes,diagnostic}}).collect())}
    fn bundle(tool:&Path,input:&Path)->Output{run(crate::spawn::executable_command(std::path::Path::new(&(tool))).arg(input).env_clear())}
    fn error(tool:&Path,input:&Path,code:i32){let r=bundle(tool,input);assert_eq!(r.status.code(),Some(1));assert!(r.stdout.is_empty(),"failed load published source bytes: {:?}",r.stdout);assert!(r.stderr.ends_with(format!("{code}\n").as_bytes()),"{}",String::from_utf8_lossy(&r.stderr));}

    #[test]
    fn scanner_uses_byte_token_boundaries_not_lines_or_substrings(){
        let valid=[
            ("import \"a.gld\"", "a.gld"),
            ("/* outer /* import \"fake\" */ end */ import /*gap*/ \"a.gld\";", "a.gld"),
            ("const s=\"escaped \\\" import \\\"fake\\\"\"\nimport \"a.gld\"", "a.gld"),
            ("fn f(){let c='}'\nlet s=\"{ import \\\"fake\\\"\"}\nimport \"a.gld\"", "a.gld"),
            ("import std.import; import \"a.gld\";", "a.gld"),
            ("// import \"fake\"\r\nimport \"путь с пробелом.gld\";", "путь с пробелом.gld"),
            ("const imported=0\nimport\t\"a.gld\"", "a.gld"),
        ];
        let mut body=String::new();for (i,(text,path)) in valid.iter().enumerate(){body+=&format!("let text{i}={}\nlet item{i}=project_test_scan(text{i},0).unwrap_or(ProjectImport::{{directive:0,start:0,end:0,next:0,found:0}})\nassert(item{i}.found==1)\nassert(text{i}.slice(item{i}.start,item{i}.end)=={})\nassert(project_test_scan(text{i},item{i}.next).unwrap_or(item{i}).found==0)\n",quote(text),quote(path));}
        for text in ["import foo", "import \"\"", "import \"x\\y\"", "import \"unfinished", "/*", "'x", "}", "fn f(){"] {body+=&format!("assert(project_test_scan({},0).is_err())\n",quote(text));}
        let temp=Temp::new();for tier in TIERS {let art=compile(&format!("{SCAN}\nfn main()->int{{{body}return 0}}"),tier);let path=temp.0.join(format!("scan_{tier:?}"));exe(&art.bytes,&path);ok(&run(&mut crate::spawn::executable_command(std::path::Path::new(&(path)))));}
    }

    #[test]
    fn cyclic_diamond_project_has_independent_postorder_and_executable_output(){
        let temp=Temp::new();
        let api="fn even(n:int)->bool;\nfn odd(n:int)->bool;\n";
        let odd_body="fn odd(n:int)->bool{if n<=0{return false}\nreturn even(n-1)}\n";
        let even_body="fn even(n:int)->bool{if n<=0{return true}\nreturn odd(n-1)}\n";
        let root_body="fn main()->int{for i in 0..24{assert(even(i)==((i&1)==0))}\nreturn 0}\n";
        fs::write(temp.0.join("api.gld"),api).unwrap();fs::write(temp.0.join("even.gld"),format!("import \"api.gld\"\nimport \"odd.gld\"\n{even_body}")).unwrap();fs::write(temp.0.join("odd.gld"),format!("import \"api.gld\"\nimport \"even.gld\"\n{odd_body}")).unwrap();let input=temp.0.join("root.gld");fs::write(&input,format!("import \"even.gld\"\nimport \"odd.gld\"\n{root_body}")).unwrap();
        // Hand-composed order from this graph: api, odd, even, root. Each file
        // import is one separator LF plus its existing LF; one LF ends a module.
        let expected=format!("{api}\n\n\n\n\n{odd_body}\n\n\n\n\n{even_body}\n\n\n\n\n{root_body}\n").into_bytes();
        for (i,tool) in tools().iter().enumerate(){for bytes in [&tool.normal,&tool.diagnostic]{let path=temp.0.join(format!("bundle_{i}"));exe(bytes,&path);let out=bundle(&path,&input);ok(&out);assert_eq!(out.stdout,expected);assert_eq!(bundle(&path,&input).stdout,expected);let art=compile(std::str::from_utf8(&out.stdout).unwrap(),TIERS[i]);let result=temp.0.join(format!("result_{i}"));exe(&art.bytes,&result);ok(&run(&mut crate::spawn::executable_command(std::path::Path::new(&(result)))));}}
    }

    #[test]
    fn inode_identity_deduplicates_aliases_and_keeps_first_spelling_base(){
        let temp=Temp::new();fs::create_dir(temp.0.join("dir")).unwrap();let leaf=temp.0.join("leaf.gld");fs::write(&leaf,"fn leaf()->int{return 7}\n").unwrap();fs::hard_link(&leaf,temp.0.join("hard.gld")).unwrap();symlink("leaf.gld",temp.0.join("link.gld")).unwrap();assert_eq!(fs::metadata(&leaf).unwrap().ino(),fs::metadata(temp.0.join("hard.gld")).unwrap().ino());
        let input=temp.0.join("aliases.gld");fs::write(&input,"import \"leaf.gld\"\nimport \"hard.gld\"\nimport \"link.gld\"\nimport \"./leaf.gld\"\nimport \"dir/../leaf.gld\"\nfn main()->int{return leaf()-7}\n").unwrap();
        fs::write(temp.0.join("dir/member.gld"),"import \"dependency.gld\"\nfn member()->int{return dependency()}\n").unwrap();fs::write(temp.0.join("dir/dependency.gld"),"fn dependency()->int{return 99}\n").unwrap();fs::write(temp.0.join("dependency.gld"),"fn dependency()->int{return 1}\n").unwrap();symlink("dir/member.gld",temp.0.join("alias.gld")).unwrap();let first=temp.0.join("first.gld");fs::write(&first,"import \"alias.gld\"\nimport \"dir/member.gld\"\nfn main()->int{return member()-1}\n").unwrap();
        for (i,tool) in tools().iter().enumerate(){let path=temp.0.join(format!("tool{i}"));exe(&tool.normal,&path);for entry in [&input,&first]{let out=bundle(&path,entry);ok(&out);let source=std::str::from_utf8(&out.stdout).unwrap();if entry==&input{assert_eq!(source.matches("fn leaf()").count(),1);}else{assert!(!source.contains("return 99"));assert_eq!(source.matches("fn member()").count(),1);}let art=compile(source,TIERS[i]);let result=temp.0.join(format!("alias_result{i}"));exe(&art.bytes,&result);ok(&run(&mut crate::spawn::executable_command(std::path::Path::new(&(result)))));}}
    }

    #[test]
    fn byte_paths_false_imports_standard_imports_and_module_separators_are_preserved(){
        let temp=Temp::new();let folder=temp.0.join("проект с пробелами");fs::create_dir(&folder).unwrap();let input=folder.join(std::ffi::OsString::from_vec(vec![255,b' ',b'\n']));let leaf="fn payload()->int{return 11}// no final newline";fs::write(folder.join("модуль один.gld"),leaf).unwrap();let root="// import \"not-a-file.gld\"\n/* nested /* import \"not-a-file.gld\" */ end */\nimport std.ascii;\nimport \"модуль один.gld\"; // comment\nconst message=\"import \\\"not-a-file.gld\\\"\"\nfn main()->int{let brace='}'\nreturn payload()-11}\n";fs::write(&input,root).unwrap();
        let begin=root.find("import \"модуль").unwrap();let end=begin+"import \"модуль один.gld\";".len();let expected=format!("{leaf}\n{}\n{}\n",&root[..begin],&root[end..]).into_bytes();
        for (i,tool) in tools().iter().enumerate(){let path=temp.0.join(format!("tool{i}"));exe(&tool.normal,&path);let out=bundle(&path,&input);ok(&out);assert_eq!(out.stdout,expected);let art=compile(std::str::from_utf8(&out.stdout).unwrap(),TIERS[i]);let result=temp.0.join(format!("path_result{i}"));exe(&art.bytes,&result);ok(&run(&mut crate::spawn::executable_command(std::path::Path::new(&(result)))));}
    }

    #[test]
    fn errors_and_fixed_capacities_never_publish_a_truncated_project(){
        let temp=Temp::new();let cases=[("missing_dep",b"import \"missing.gld\"\n".to_vec(),-2),("invalid_utf8",vec![255],-84),("nul",vec![0],-22),("malformed",b"import \"\"\n".to_vec(),-22),("bare",b"import foo\n".to_vec(),-95),("syntax",b"/* unterminated".to_vec(),-22),("overflow",vec![32;262145],-27)];for (name,data,_) in &cases{fs::write(temp.0.join(name),data).unwrap();}
        let exact=temp.0.join("exact");let mut data=b"fn main()->int{return 0}\n//".to_vec();data.resize(262144,b'x');fs::write(&exact,&data).unwrap();
        // 64 unique files fit; the next unique inode does not. Gray cycle edges
        // do not consume another slot even with a completely full node table.
        for i in 0..65{fs::write(temp.0.join(format!("n{i}.gld")),if i==64{"import \"n1.gld\"\n".to_string()}else{format!("import \"n{}.gld\"\n",i+1)}).unwrap();}
        let root64=temp.0.join("n1.gld");let root65=temp.0.join("n0.gld");
        let self_alias=temp.0.join("full.gld");let mut self_data=b"import \"alias.gld\"\n//".to_vec();self_data.resize(262144,b'x');fs::write(&self_alias,&self_data).unwrap();fs::hard_link(&self_alias,temp.0.join("alias.gld")).unwrap();
        let mut deep=temp.0.clone();for _ in 0..16{deep=deep.join("d".repeat(96));fs::create_dir(&deep).unwrap();}
        for n in 0..48{fs::write(deep.join(format!("m{n}.gld")),if n==47{"// end\n".to_string()}else{format!("import \"m{}.gld\"\n",n+1)}).unwrap();}

        for (i,tool) in tools().iter().enumerate(){let path=temp.0.join(format!("tool{i}"));exe(&tool.normal,&path);for(name,_,code)in &cases{error(&path,&temp.0.join(name),*code);}error(&path,&temp.0,-22);error(&path,&temp.0.join("absent"),-2);error(&path,&root65,-7);error(&path,&deep.join("m0.gld"),-36);error(&path,Path::new(&"x".repeat(5000)),-36);let full_alias=bundle(&path,&self_alias);ok(&full_alias);let full=bundle(&path,&root64);ok(&full);let out=bundle(&path,&exact);ok(&out);let mut expected=data.clone();expected.push(b'\n');assert_eq!(out.stdout,expected);assert_eq!(run(&mut crate::spawn::executable_command(std::path::Path::new(&(&path)))).status.code(),Some(64));let child=crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(&exact).stdout(fs::OpenOptions::new().write(true).open("/dev/full").unwrap()).stderr(Stdio::piped()), std::path::Path::new(&(&path))).unwrap();let r=child.wait_with_output().unwrap();assert_eq!(r.status.code(),Some(1));assert!(r.stderr.ends_with(b"-28\n"));}
    }

    #[test]
    fn repeated_graph_load_success_and_failure_close_every_open_descriptor(){
        let temp=Temp::new();let root=temp.0.join("root");fs::write(&root,"// empty module\n").unwrap();let invalid=temp.0.join("invalid");fs::write(&invalid,[255]).unwrap();let missing=temp.0.join("dependency");fs::write(&missing,"import \"absent\"\n").unwrap();
        // Read imported production modules through B0 only to build the test
        // executable. All repeated project reads are native Golda operations.
        let imports=Path::new(env!("CARGO_MANIFEST_DIR")).join("selfhost/driver/project_loader.gld");
        let source=format!(r#"import "{}"
fn main()->int{{
let baseline=host_open("/dev/null",0)
assert(baseline==3)
assert(host_close(baseline)==0)
let mut paths:[u8;4096]=[u8(0);4096]
let mut sources:[u8;4096]=[u8(0);4096]
let mut nodes:[int;64]=[0;64]
let mut state:[int;4]=[0;4]
let mut stack:[int;16]=[0;16]
let mut order:[int;8]=[0;8]
let mut grey:[int;1]=[0;1]
let mut black:[int;1]=[0;1]
let mut scratch:[u8;1024]=[u8(0);1024]
for i in 0..64{{
assert(project_graph(host_arg_at(1),&mut paths,&mut sources,&mut nodes,&mut state,&mut stack,&mut order,&mut grey,&mut black,&mut scratch).unwrap_or(-1)==1)
assert(project_graph(host_arg_at(2),&mut paths,&mut sources,&mut nodes,&mut state,&mut stack,&mut order,&mut grey,&mut black,&mut scratch).is_err())
assert(project_graph(host_arg_at(3),&mut paths,&mut sources,&mut nodes,&mut state,&mut stack,&mut order,&mut grey,&mut black,&mut scratch).is_err())
assert(project_graph(host_arg_at(4),&mut paths,&mut sources,&mut nodes,&mut state,&mut stack,&mut order,&mut grey,&mut black,&mut scratch).is_err())
let next=host_open("/dev/null",0)
assert(next==baseline)
assert(host_close(next)==0)
}}
return 0}}
"#,imports.display());let input=temp.0.join("cleanup.gld");fs::write(&input,source).unwrap();for tier in TIERS{let art=golda::compile_file_with_options(&input,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();let path=temp.0.join(format!("cleanup{tier:?}"));exe(&art.bytes,&path);ok(&run(crate::spawn::executable_command(std::path::Path::new(&(path))).arg(&root).arg(&invalid).arg(&missing).arg(temp.0.join("absent"))));}
    }

    #[test]
    fn clamped_indices_and_synchronous_path_handles_do_not_fabricate_borrows(){
        let source=r#"fn open_local()->int{
let path:[u8;9]=[u8(47),u8(100),u8(101),u8(118),u8(47),u8(110),u8(117),u8(108),u8(108)]
return host_open(bytes_as_str(&path),0)
}
fn main()->int{
let fd=open_local()
assert(fd==3)
assert(host_close(fd)==0)
let bytes:[u8;3]=[u8(65),u8(66),u8(67)]
let data:&[u8]=&bytes
let origin=black_box(0)
let zero=origin&0
let head=data.slice(zero,zero+1)
assert(len(head)==1)
assert(head[0]==65)
assert(len(data.slice(-999,999))==3)
assert(len(data.slice(999,-999))==0)
return 0}"#;
        use golda::{ast::{SirExpr,SirStmt,Type,LocalSlot},stdlib::StdFn};
        let mut base=golda::frontend::SinglePassCompiler::new(source,TargetOs::LinuxX86_64).compile_unoptimized().unwrap();
        let main=base.funcs.iter_mut().find(|f|f.name=="main").unwrap();let data=main.locals.iter().position(|s|s.name=="data").unwrap();let origin=main.locals.iter().position(|s|s.name=="origin").unwrap();
        let c=|func,args|SirExpr::StdCall{func,args};
        for statement in &mut main.body {if let SirStmt::Let{slot,init}=statement {if *slot==origin {*init=c(StdFn::BlackBox,vec![c(StdFn::FatPtrRawPtr,vec![c(StdFn::BytesAsStr,vec![SirExpr::Var(data)])])]);}}}
        golda::sir_verify::verify_program(&base).unwrap();
        let temp=Temp::new();for tier in TIERS{let mut p=base.clone();golda::tiers::optimize_program_with_tier(&mut p,tier,&CpuFeatures::baseline(),None).unwrap();let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary(&p,TargetOs::LinuxX86_64).unwrap();let path=temp.0.join(format!("views{tier:?}"));exe(&bytes,&path);ok(&run(&mut crate::spawn::executable_command(std::path::Path::new(&(path)))));}
        let mut invalid=golda::frontend::SinglePassCompiler::new("fn main()->int{let bytes:[u8;1]=[u8(65)]\nlet raw:&[u8]=&bytes\nreturn len(raw.slice(0,1))}",TargetOs::LinuxX86_64).compile_unoptimized().unwrap();let raw=invalid.funcs[0].locals.iter().position(|s|s.name=="raw").unwrap();for statement in &mut invalid.funcs[0].body {if let SirStmt::Let{slot,init}=statement {if *slot==raw {*init=c(StdFn::FatPtrMake,vec![SirExpr::Int(123),SirExpr::Int(1)]);}}}
        assert_eq!(golda::sir_verify::verify_program(&invalid).err().unwrap().code,"E0901");
        let mut invalid=golda::frontend::SinglePassCompiler::new("fn main()->int{let bytes:[u8;1]=[u8(65)]\nlet data:&[u8]=&bytes\nlet text=bytes_as_str(data)\nreturn 0}",TargetOs::LinuxX86_64).compile_unoptimized().unwrap();let main=&mut invalid.funcs[0];let text=main.locals.iter().position(|s|s.name=="text").unwrap();let slot=main.locals.len();main.locals.push(LocalSlot{name:"laundered".to_string(),ty:Type::Slice{elem:Box::new(Type::BitInt{signed:false,bits:8}),mutable:true},qword_count:2});let tail=main.body.pop().unwrap();main.body.push(SirStmt::Let{slot,init:c(StdFn::FatPtrMake,vec![c(StdFn::FatPtrRawPtr,vec![SirExpr::Var(text)]),c(StdFn::StrLen,vec![SirExpr::Var(text)])])});main.body.push(tail);
        assert_eq!(golda::sir_verify::verify_program(&invalid).err().unwrap().code,"E0901");
    }
}

#[test]
fn bits_container_suite_is_green_at_every_tier(){
    // Step 2b put the loader's colour onto `Bits`, so the container suite is now a load-bearing gate —
    // and until this test existed, nothing in CI compiled it: the four tiers were re-measured by hand
    // through §6.6. It runs `golda test` (the CLI, not `compile_file_*`) because the .gld suite is the
    // artifact, and it lives in `selfhost/core/project_bits_tests.gld` rather than beside the API: a
    // `test` block in an imported module is linked into every importer, which measured 29 522 ->
    // 88 522 bytes on `project_bundle.gld` at -O0 (docs §4.2 note 10).
    let root=std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let suite=root.join("selfhost/core/project_bits_tests.gld");
    assert!(suite.exists(),"missing container suite: {}",suite.display());
    for tier in ["-O0","-O1","-O2","-O3"] {
        let out=std::process::Command::new(env!("CARGO_BIN_EXE_golda")).current_dir(&root)
            .arg("test").arg(tier).arg(&suite).output().unwrap();
        let text=format!("{}{}",String::from_utf8_lossy(&out.stdout),String::from_utf8_lossy(&out.stderr));
        assert_eq!(out.status.code(),Some(0),"golda test {tier} on {} failed:\n{}",suite.display(),text);
        assert!(!text.contains("[FAIL]"),"{tier} reported a failing container test:\n{text}");
        assert!(!text.contains("error["),"{tier} failed to verify the container:\n{text}");
        let passed=text.matches("[PASS]").count();
        assert!(passed>=12,"expected the whole T-B suite at {tier}, saw {passed} passing lines:\n{text}");
    }
}

#[test]
fn worklist_container_suite_is_green_at_every_tier(){
    // Step 3 moved the traversal's resume cursor out of node record word 6 and into `WorkItem.cursor`,
    // so `selfhost/core/project_worklist.gld` is now load-bearing for every driver tool. Same gate
    // shape as the Bits one above: `golda test` on the .gld suite, all four tiers, no `[FAIL]`, no
    // `error[`, and the whole T-W list passing. The API file is also checked to hold no tests at all,
    // because a `test` block that migrates back beside the API is silently paid for by every importer
    // (docs §4.2 note 10: 29 522 -> 88 522 bytes on `project_bundle.gld` at -O0).
    let root=std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let suite=root.join("selfhost/core/project_worklist_tests.gld");
    let api=root.join("selfhost/core/project_worklist.gld");
    assert!(suite.exists(),"missing container suite: {}",suite.display());
    assert!(api.exists(),"missing container: {}",api.display());
    for tier in ["-O0","-O1","-O2","-O3"] {
        let out=std::process::Command::new(env!("CARGO_BIN_EXE_golda")).current_dir(&root)
            .arg("test").arg(tier).arg(&suite).output().unwrap();
        let text=format!("{}{}",String::from_utf8_lossy(&out.stdout),String::from_utf8_lossy(&out.stderr));
        assert_eq!(out.status.code(),Some(0),"golda test {tier} on {} failed:\n{}",suite.display(),text);
        assert!(!text.contains("[FAIL]"),"{tier} reported a failing container test:\n{text}");
        assert!(!text.contains("error["),"{tier} failed to verify the container:\n{text}");
        let passed=text.matches("[PASS]").count();
        assert!(passed>=10,"expected the whole T-W suite at {tier}, saw {passed} passing lines:\n{text}");
        let bare=std::process::Command::new(env!("CARGO_BIN_EXE_golda")).current_dir(&root)
            .arg("test").arg(tier).arg(&api).output().unwrap();
        let bare_text=format!("{}{}",String::from_utf8_lossy(&bare.stdout),String::from_utf8_lossy(&bare.stderr));
        assert_eq!(bare.status.code(),Some(0),"golda test {tier} on {} failed:\n{}",api.display(),bare_text);
        assert!(bare_text.contains("running 0 tests"),"{tier} found tests inside the API file:\n{bare_text}");
    }
}

#[path = "support/spawn.rs"]
mod spawn;
