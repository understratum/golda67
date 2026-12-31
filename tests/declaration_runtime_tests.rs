#![forbid(unsafe_code)]
//! Temporary B0 declaration/module contract harness; independent scalar oracles
//! and native executions are evidence only for the exercised inputs.
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None)}

#[test]
fn declaration_signature_and_single_definition_seals(){
    let cases=[
        "fn f(x:int)->int;\nfn f(x:bool)->int{return 0}",
        "fn f(x:u5)->int;\nfn f(x:u6)->int{return 0}",
        "fn f(x:int[0..7])->int;\nfn f(x:int[0..8])->int{return 0}",
        "fn f(x:int)->int;\nfn f(x:int)->bool{return true}",
        "fn f(x:int)->int;\nfn f()->int{return 0}",
        "fn f(x:&[u8])->int;\nfn f(x:&mut[u8])->int{return 0}",
        "fn f(comptime x:int)->int;\nfn f(x:int)->int{return x}",
        "pure fn f(x:int)->int;\nfn f(x:int)->int{return x}",
        "fn f(x:int)->int;\npure fn f(x:int)->int{return x}",
        "fn f()->int{return 1}\nfn f()->int{return 2}",
        "fn f(x:int)->int;\nfn f(x:bool)->int;",
        "fn f[T](x:T)->T{return x}\nfn f[T](x:T)->T{return x}",
        "fn f[T](x:T)->T{return x}\nfn f(x:int)->int{return x}",
        "fn f(x:int)->int;\nfn f[T](x:T)->T{return x}",
        "fn f[T](x:T)->T;",
    ];
    for tier in TIERS{for source in cases{assert_eq!(compile(&format!("{source}\nfn main()->int{{return 0}}"),tier).err().unwrap().code,"E0112","{source} {tier:?}");}}
}

#[test]
fn unresolved_declarations_fail_even_when_unused_and_diagnostics_are_stable(){
    for tier in TIERS{for source in ["fn missing()->int;\nfn main()->int{return 0}","fn main()->int;","pure fn missing()->int;\nfn main()->int{return 0}"]{assert_eq!(compile(source,tier).err().unwrap().code,"E0113");}
        for _ in 0..8{let error=compile("fn zebra()->int;\nfn alpha()->int;\nfn main()->int{return 0}",tier).err().unwrap();assert_eq!(error.code,"E0113");assert!(error.title.contains("zebra"));}
        // No implicit pre-scan added: historical undeclared forward call stays E0012.
        assert_eq!(compile("fn main()->int{return later(7)}\nfn later(x:int)->int{return x}",tier).err().unwrap().code,"E0012");
    }
}

#[test]
fn contracts_alpha_rename_but_do_not_change_or_disappear(){
    let valid="pure fn f(x:int)->int requires x>=0 ensures result>=x;\npure fn f(y:int)->int requires y>=0 ensures result>=y{return y}\npure fn f(z:int)->int requires z>=0 ensures result>=z;\nfn main()->int{return f(7)-7}";
    for tier in TIERS{compile(valid,tier).unwrap();}
    for source in [
        "fn f(x:int)->int requires x>=0;\nfn f(x:int)->int{return x}",
        "fn f(x:int)->int ensures result>=0;\nfn f(x:int)->int{return x}",
        "fn f(x:int)->int requires x>=0;\nfn f(x:int)->int requires x>0{return x}",
        "fn f(x:int,y:int)->int requires x>=y;\nfn f(a:int,b:int)->int requires b>=a{return a}",
        "fn f(result:int)->int ensures result>=0;\nfn f(x:int)->int ensures x>=0{return x}",
        "fn f(result:int,other:int) ensures result>=0;\nfn f(x:int,result:int) ensures result>=0{return}",
    ]{for tier in TIERS{assert_eq!(compile(&format!("{source}\nfn main()->int{{return 0}}"),tier).err().unwrap().code,"E0112","{source}");}}
}

#[test]
fn prototypes_do_not_fabricate_ctfe_purity_lifetimes_or_contract_proofs(){
    for tier in TIERS{
        assert_eq!(compile("pure fn later()->int;\nconst N=later()\npure fn later()->int{return 7}\nfn main()->int{return N}",tier).err().unwrap().code,"E0402");
        for src in [
            "pure fn later()->int;\npure fn later()->int{return host_arg_count()}\nfn main()->int{return 0}",
            "fn f(x:int)->int requires x>0;\nfn main()->int{return f(0)}\nfn f(x:int)->int requires x>0{return x}",
            "fn f(x:int)->int ensures result>x;\nfn f(x:int)->int ensures result>x{return x}\nfn main()->int{return 0}",
            "fn bad()->&[int];\nfn bad()->&[int]{let a:[int;1]=[7]\nreturn &a}\nfn main()->int{return 0}",
        ]{assert!(compile(src,tier).is_err(),"{src}");}
        compile("fn f()->int{return 7}\nfn f()->int;\npure fn g()->int{return f()}\nconst N=g()\nfn main()->int{return N-7}",tier).unwrap();
    }
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native{
    use super::*;
    use std::{path::{Path,PathBuf},process::{Command,Output},os::unix::fs::PermissionsExt,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("golda_declarations_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir_all(&p).unwrap();Self(p)}}impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    fn exe(bytes:&[u8],path:&Path){std::fs::write(path,bytes).unwrap();std::fs::set_permissions(path,std::fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(cmd:&mut Command)->Output{
        let path = cmd.get_program().to_os_string();
        crate::spawn::try_output_command(cmd, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{error}"))
    }
    fn ok(r:Output){assert_eq!(r.status.code(),Some(0),"stdout={:?}, stderr={:?}",r.stdout,r.stderr);}
    fn file(path:&Path,tier:OptTier)->Result<golda::BuildArtifact,String>{golda::compile_file_with_options(path,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None)}

    #[test]
    fn mutual_recursion_agrees_with_independent_scalar_oracles_and_native(){
        for tier in TIERS{for n in 0..24{let source=format!("fn odd(n:int)->bool;\nfn even(n:int)->bool{{if n<=0{{return true}}\nreturn odd(n-1)}}\nfn odd(x:int)->bool{{if x<=0{{return false}}\nreturn even(x-1)}}\nfn main()->int{{if even({n}){{return 0}}\nreturn 1}}");let art=compile(&source,tier).unwrap();let expected=i64::from(n%2!=0);let value=golda::reference_eval::Value::Int(expected);if n<8 {let baseline=golda::frontend::SinglePassCompiler::new(&source,TargetOs::LinuxX86_64).compile_unoptimized().unwrap();golda::sir_verify::verify_program(&baseline).unwrap();assert_eq!(golda::reference_eval::evaluate(&baseline,"main",&[],&mut 100000).unwrap(),value);let vm=golda::oracle_vm::PreparedProgram::new(&baseline).unwrap();assert_eq!(vm.execute("main",&[],&mut 100000,&mut golda::oracle_vm::Scratch::default()).unwrap(),value);assert_eq!(golda::memory_oracle::execute(&baseline,&[],Default::default()).unwrap().return_code,expected);}let tmp=Temp::new();let path=tmp.0.join("program");exe(&art.bytes,&path);assert_eq!(run(&mut crate::spawn::executable_command(std::path::Path::new(&(path)))).status.code(),Some(expected as i32));}}
    }

    #[test]
    fn project_fixture_typed_returns_tests_and_deterministic_binary(){
        let source=Path::new(env!("CARGO_MANIFEST_DIR")).join("selfhost/r1/declarations/probe.gld");let tmp=Temp::new();for tier in TIERS{let first=file(&source,tier).unwrap();assert_eq!(first.bytes,file(&source,tier).unwrap().bytes);for diagnostic in [false,true]{let path=tmp.0.join(format!("probe_{tier:?}_{diagnostic}"));exe(&golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&first.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,diagnostic).unwrap(),&path);ok(run(&mut crate::spawn::executable_command(std::path::Path::new(&(path)))));}}
    }

    #[test]
    fn cyclic_diamond_imports_share_declared_global_identity_and_reject_duplicates(){
        let tmp=Temp::new();std::fs::write(tmp.0.join("interface.gld"),"fn left(n:int)->int;\nfn right(n:int)->int;\n").unwrap();std::fs::write(tmp.0.join("left.gld"),"import \"interface.gld\"\nimport \"right.gld\"\nfn left(n:int)->int{if n<=0{return 0}\nreturn right(n-1)+1}\n").unwrap();std::fs::write(tmp.0.join("right.gld"),"import \"interface.gld\"\nimport \"left.gld\"\nfn right(n:int)->int{if n<=0{return 0}\nreturn left(n-1)+1}\n").unwrap();let entry=tmp.0.join("main.gld");std::fs::write(&entry,"import \"left.gld\"\nimport \"right.gld\"\nfn main()->int{return left(13)-13}\n").unwrap();
        for tier in TIERS{let artifact=file(&entry,tier).unwrap();assert_eq!(artifact.program.funcs.iter().filter(|f|f.name=="left").count(),1);let path=tmp.0.join(format!("cycle_{tier:?}"));exe(&artifact.bytes,&path);ok(run(&mut crate::spawn::executable_command(std::path::Path::new(&(path)))));}
        std::fs::write(tmp.0.join("other.gld"),"fn left(n:int)->int{return n}\n").unwrap();std::fs::write(&entry,"import \"left.gld\"\nimport \"other.gld\"\nfn main()->int{return 0}").unwrap();assert!(file(&entry,OptTier::O0).err().unwrap().contains("E0112"));
        std::fs::write(&entry,"import \"interface.gld\"\nfn main()->int{return 0}").unwrap();assert!(file(&entry,OptTier::O0).err().unwrap().contains("E0113"));
    }

    #[test]
    fn forward_owned_and_borrowed_abi_retains_mandatory_safety_checks(){
        let src="fn echo(s:str)->str;\nfn sum(data:&[u5])->int;\nfn main()->int{let text=echo(\"preserved\")\nassert(text==\"preserved\")\nlet data:[u5;3]=[u5(1),u5(7),u5(23)]\nassert(sum(&data)==31)\nreturn 0}\nfn echo(value:str)->str{return value}\nfn sum(input:&[u5])->int{let mut result=0\nfor i in 0..len(input){result=result+i64(input[i])}\nreturn result}";
        let tmp=Temp::new();for tier in TIERS{let artifact=compile(src,tier).unwrap();let path=tmp.0.join(format!("abi_{tier:?}"));exe(&artifact.bytes,&path);ok(run(&mut crate::spawn::executable_command(std::path::Path::new(&(path)))));}
    }
}

#[path = "support/spawn.rs"]
mod spawn;

mod source_graph_tests {
    use golda::ast::{OptTier, TargetOs};
    use golda::cpu::CpuFeatures;
    use golda::frontend::source_graph::{
        SourceDeclaration, SourceModuleGraph, SourceModuleIdentity, SourceModuleInput,
    };

    fn id(device: u64, inode: u64) -> SourceModuleIdentity {
        SourceModuleIdentity::new(device, inode)
    }

    fn input(
        identity: SourceModuleIdentity,
        path: impl AsRef<[u8]>,
        source: impl Into<String>,
    ) -> SourceModuleInput {
        SourceModuleInput::new(identity, path, source)
    }

    fn compile_unoptimized(
        graph: &SourceModuleGraph,
    ) -> Result<golda::ast::CompiledProgram, golda::diag::Diagnostic> {
        graph.compile_unoptimized(TargetOs::LinuxX86_64, CpuFeatures::baseline())
    }

    #[test]
    fn order_and_first_spelling_are_independent_of_record_enumeration() {
        let root = id(1, 1);
        let left = id(2, 2);
        let right = id(3, 3);
        let shared = id(4, 4);
        let shared_source = "fn shared()->int{return 7}\n";
        let records = vec![
            input(
                root,
                "root.gld",
                "import \"left.gld\"\nimport \"right.gld\"\nimport \"z-alias.gld\"\nfn main()->int{return shared()-7}\n",
            ),
            input(
                left,
                "left.gld",
                "import \"shared.gld\"\nfn left()->int{return shared()}\n",
            ),
            input(
                right,
                "right.gld",
                "import \"shared.gld\"\nfn right()->int{return shared()}\n",
            ),
            input(shared, "shared.gld", shared_source),
            // Same opened file, different spelling.  It must not create a
            // second node or change the deterministic retained spelling.
            input(shared, "z-alias.gld", shared_source),
        ];
        let first = SourceModuleGraph::build(records.clone(), root).unwrap();
        let second = SourceModuleGraph::build(
            records.into_iter().rev().collect(),
            root,
        )
        .unwrap();
        assert_eq!(first.order(), second.order());
        assert_eq!(first.bundle(), second.bundle());
        assert_eq!(first.order(), [shared, left, right, root].as_slice());
        assert_eq!(first.module(shared).unwrap().path_bytes(), b"shared.gld");
        assert_eq!(first.ordered_modules().len(), 4);
        compile_unoptimized(&first).unwrap();
    }

    #[test]
    fn identity_substitution_and_conflicting_source_are_rejected() {
        let error = SourceModuleGraph::build(
            vec![
                input(id(1, 1), "same.gld", "fn one()->int{return 1}\n"),
                input(id(2, 2), "same.gld", "fn two()->int{return 2}\n"),
            ],
            id(1, 1),
        )
        .unwrap_err();
        assert_eq!(error.code, "E0112");

        let error = SourceModuleGraph::build(
            vec![
                input(id(1, 1), "one.gld", "fn one()->int{return 1}\n"),
                input(id(1, 1), "two.gld", "fn two()->int{return 2}\n"),
            ],
            id(1, 1),
        )
        .unwrap_err();
        assert_eq!(error.code, "E0112");

        let error = SourceModuleGraph::build(
            vec![
                SourceModuleInput::with_declarations(
                    id(12, 1),
                    "one.gld",
                    "",
                    vec![SourceDeclaration::new("fn value()->int;")],
                ),
                SourceModuleInput::with_declarations(
                    id(12, 1),
                    "two.gld",
                    "",
                    vec![SourceDeclaration::new("fn value()->bool;")],
                ),
            ],
            id(12, 1),
        )
        .unwrap_err();
        assert_eq!(error.code, "E0112");
    }

    #[test]
    fn first_discovered_alias_controls_spelling_and_dependency_base() {
        let root = id(16, 1);
        let member = id(16, 2);
        let root_dependency = id(16, 3);
        let member_source =
            "import \"dependency.gld\"\nfn member()->int{return dependency()}\n";
        let graph = SourceModuleGraph::build(
            vec![
                input(
                    root,
                    "root.gld",
                    "import \"z-alias.gld\"\nimport \"dir/member.gld\"\nfn main()->int{return member()-1}\n",
                ),
                input(member, "dir/member.gld", member_source),
                input(member, "z-alias.gld", member_source),
                input(
                    root_dependency,
                    "dependency.gld",
                    "fn dependency()->int{return 1}\n",
                ),
            ],
            root,
        )
        .unwrap();
        assert_eq!(graph.module(member).unwrap().path_bytes(), b"z-alias.gld");
        assert_eq!(
            graph.module(member).unwrap().dependencies,
            vec![root_dependency]
        );
        assert_eq!(
            graph.order(),
            [root_dependency, member, root].as_slice()
        );
        compile_unoptimized(&graph).unwrap();
    }

    #[test]
    fn aliases_do_not_move_the_relative_dependency_base() {
        let root = id(15, 1);
        let other = id(15, 2);
        let source = "import \"dep.gld\"\nfn main()->int{return 0}\n";
        let error = SourceModuleGraph::build(
            vec![
                input(root, "a/main.gld", source),
                input(root, "b/main.gld", source),
                input(other, "b/dep.gld", "fn dep()->int{return 1}\n"),
            ],
            root,
        )
        .unwrap_err();
        assert_eq!(error.code, "E0016");
    }

    #[test]
    fn utf8_space_and_non_utf8_spellings_remain_byte_preserving() {
        let root = id(10, 1);
        let dependency = id(10, 2);
        let root_path = "проект с пробелами/main.gld";
        let graph = SourceModuleGraph::build_from_path(
            vec![
                input(
                    root,
                    root_path,
                    "import \"модуль один.gld\"\nfn main()->int{return payload()-11}\n",
                ),
                input(
                    dependency,
                    "проект с пробелами/модуль один.gld",
                    "fn payload()->int{return 11}\n",
                ),
            ],
            root_path,
        )
        .unwrap();
        assert_eq!(graph.order(), [dependency, root].as_slice());
        compile_unoptimized(&graph).unwrap();

        let raw_path = vec![0xff, b' ', b'\n'];
        let raw = id(11, 1);
        let graph = SourceModuleGraph::build_from_path(
            vec![input(raw, &raw_path, "fn main()->int{return 0}\n")],
            &raw_path,
        )
        .unwrap();
        assert_eq!(graph.module(raw).unwrap().path_bytes(), raw_path.as_slice());
    }

    #[test]
    fn scanner_ignores_false_imports_and_preserves_standard_directives() {
        let root = id(20, 1);
        let dependency = id(20, 2);
        let source = r#"// import "not-a-file.gld"
/* nested /* import "also-not-a-file.gld" */ end */
const text = "import \"not-a-file.gld\""
import std.ascii;
import "dep one.gld"; // trailing comment
fn main()->int{return 0}
"#;
        let graph = SourceModuleGraph::build(
            vec![
                input(root, "main.gld", source),
                input(dependency, "dep one.gld", "fn payload()->int{return 1}\n"),
            ],
            root,
        )
        .unwrap();
        let bundle = graph.bundle();
        assert!(bundle.contains("import std.ascii;"));
        assert!(bundle.contains("// import \"not-a-file.gld\""));
        assert!(bundle.contains("nested /* import \"also-not-a-file.gld\" */"));
        assert!(!bundle.contains("import \"dep one.gld\";"));
        assert_eq!(graph.order(), [dependency, root].as_slice());
    }

    #[test]
    fn explicit_prototypes_support_cross_file_mutual_recursion() {
        let interface = id(30, 1);
        let even = id(30, 2);
        let odd = id(30, 3);
        let main = id(30, 4);
        let graph = SourceModuleGraph::build(
            vec![
                input(
                    interface,
                    "interface.gld",
                    "fn even(n:int)->bool;\nfn odd(n:int)->bool;\n",
                ),
                input(
                    even,
                    "even.gld",
                    "import \"interface.gld\"\nimport \"odd.gld\"\nfn even(n:int)->bool{if n<=0{return true}\nreturn odd(n-1)}\n",
                ),
                input(
                    odd,
                    "odd.gld",
                    "import \"interface.gld\"\nimport \"even.gld\"\nfn odd(n:int)->bool{if n<=0{return false}\nreturn even(n-1)}\n",
                ),
                input(
                    main,
                    "main.gld",
                    "import \"even.gld\"\nimport \"odd.gld\"\nfn main()->int{if even(4){return 0}\nreturn 1}\n",
                ),
            ],
            main,
        )
        .unwrap();
        let program = compile_unoptimized(&graph).unwrap();
        assert_eq!(program.funcs.iter().filter(|f| f.name == "even").count(), 1);
        assert_eq!(program.funcs.iter().filter(|f| f.name == "odd").count(), 1);
        let value = golda::reference_eval::evaluate(&program, "main", &[], &mut 100000).unwrap();
        assert_eq!(value, golda::reference_eval::Value::Int(0));
    }

    #[test]
    fn undeclared_forward_and_undeclared_mutual_calls_remain_e0012() {
        let single = id(40, 1);
        let graph = SourceModuleGraph::build(
            vec![input(
                single,
                "single.gld",
                "fn main()->int{return later(7)}\nfn later(x:int)->int{return x}\n",
            )],
            single,
        )
        .unwrap();
        assert_eq!(compile_unoptimized(&graph).unwrap_err().code, "E0012");

        let a = id(41, 1);
        let b = id(41, 2);
        let cyclic = SourceModuleGraph::build(
            vec![
                input(
                    a,
                    "a.gld",
                    "import \"b.gld\"\nfn a()->int{return b()}\n",
                ),
                input(
                    b,
                    "b.gld",
                    "import \"a.gld\"\nfn b()->int{return a()}\n",
                ),
            ],
            a,
        )
        .unwrap();
        assert_eq!(compile_unoptimized(&cyclic).unwrap_err().code, "E0012");
    }

    #[test]
    fn duplicate_definitions_across_files_are_rejected() {
        let root = id(50, 1);
        let a = id(50, 2);
        let b = id(50, 3);
        let graph = SourceModuleGraph::build(
            vec![
                input(
                    root,
                    "main.gld",
                    "import \"a.gld\"\nimport \"b.gld\"\nfn main()->int{return 0}\n",
                ),
                input(a, "a.gld", "fn duplicate()->int{return 1}\n"),
                input(b, "b.gld", "fn duplicate()->int{return 2}\n"),
            ],
            root,
        )
        .unwrap();
        assert_eq!(compile_unoptimized(&graph).unwrap_err().code, "E0112");
    }

    #[test]
    fn duplicate_non_function_definitions_are_rejected_across_files() {
        for (left_source, right_source) in [
            ("const value=1\n", "const value=2\n"),
            (
                "struct Value { x:int }\n",
                "struct Value { x:int }\n",
            ),
            (
                "const value=1\n",
                "fn value()->int{return 2}\n",
            ),
        ] {
            let root = id(55, 1);
            let left = id(55, 2);
            let right = id(55, 3);
            let graph = SourceModuleGraph::build(
                vec![
                    input(
                        root,
                        "main.gld",
                        "import \"left.gld\"\nimport \"right.gld\"\nfn main()->int{return 0}\n",
                    ),
                    input(left, "left.gld", left_source),
                    input(right, "right.gld", right_source),
                ],
                root,
            )
            .unwrap();
            assert_eq!(compile_unoptimized(&graph).unwrap_err().code, "E0112");
        }
    }

    #[test]
    fn missing_and_bare_local_imports_are_rejected() {
        let root = id(60, 1);
        for source in [
            "import \"missing.gld\"\nfn main()->int{return 0}\n",
            "import missing\nfn main()->int{return 0}\n",
        ] {
            let error = SourceModuleGraph::build(
                vec![input(root, "main.gld", source)],
                root,
            )
            .unwrap_err();
            assert_eq!(error.code, "E0016");
        }
    }

    #[test]
    fn explicit_declaration_records_support_cross_file_mutual_recursion() {
        let interface = id(80, 1);
        let even = id(80, 2);
        let odd = id(80, 3);
        let main = id(80, 4);
        let graph = SourceModuleGraph::build(
            vec![
                SourceModuleInput::with_declarations(
                    interface,
                    "interface.gld",
                    "",
                    vec![
                        SourceDeclaration::new("fn even(n:int)->bool;"),
                        SourceDeclaration::new("fn odd(n:int)->bool;"),
                    ],
                ),
                input(
                    even,
                    "even.gld",
                    "import \"interface.gld\"\nimport \"odd.gld\"\nfn even(n:int)->bool{if n<=0{return true}\nreturn odd(n-1)}\n",
                ),
                input(
                    odd,
                    "odd.gld",
                    "import \"interface.gld\"\nimport \"even.gld\"\nfn odd(n:int)->bool{if n<=0{return false}\nreturn even(n-1)}\n",
                ),
                input(
                    main,
                    "main.gld",
                    "import \"even.gld\"\nimport \"odd.gld\"\nfn main()->int{if even(4){return 0}\nreturn 1}\n",
                ),
            ],
            main,
        )
        .unwrap();
        assert_eq!(graph.module(interface).unwrap().declarations.len(), 2);
        compile_unoptimized(&graph).unwrap();
    }

    #[test]
    fn declaration_records_can_reference_types_from_other_modules() {
        let types = id(85, 1);
        let interface = id(85, 2);
        let implementation = id(85, 3);
        let main = id(85, 4);
        let graph = SourceModuleGraph::build(
            vec![
                input(types, "types.gld", "struct Pair { x:int }\n"),
                SourceModuleInput::with_declarations(
                    interface,
                    "interface.gld",
                    "import \"types.gld\"\n",
                    vec![SourceDeclaration::new("fn make()->Pair;")],
                ),
                input(
                    implementation,
                    "impl.gld",
                    "import \"interface.gld\"\nimport \"types.gld\"\nfn make()->Pair{return new Pair { x: 7 }}\n",
                ),
                input(
                    main,
                    "main.gld",
                    "import \"impl.gld\"\nfn main()->int{return 0}\n",
                ),
            ],
            main,
        )
        .unwrap();
        compile_unoptimized(&graph).unwrap();
    }

    #[test]
    fn declaration_records_conflicts_and_invalid_contents_fail_closed() {
        let root = id(90, 1);
        let left = id(90, 2);
        let right = id(90, 3);
        let graph = SourceModuleGraph::build(
            vec![
                input(
                    root,
                    "main.gld",
                    "import \"left.gld\"\nimport \"right.gld\"\nfn main()->int{return 0}\n",
                ),
                SourceModuleInput::with_declarations(
                    left,
                    "left.gld",
                    "",
                    vec![SourceDeclaration::new("fn value()->int;")],
                ),
                SourceModuleInput::with_declarations(
                    right,
                    "right.gld",
                    "",
                    vec![SourceDeclaration::new("fn value()->bool;")],
                ),
            ],
            root,
        )
        .unwrap();
        assert_eq!(compile_unoptimized(&graph).unwrap_err().code, "E0112");

        for source in [
            "",
            "fn value()->int{return 1}",
            "fn value()->int; fn other()->int;",
            "const value=1",
        ] {
            let error = SourceModuleGraph::build(
                vec![SourceModuleInput::with_declarations(
                    id(91, 1),
                    "main.gld",
                    "fn main()->int{return 0}",
                    vec![SourceDeclaration::new(source)],
                )],
                id(91, 1),
            )
            .unwrap_err();
            assert!(matches!(error.code, "E0016" | "E0112"));
        }
    }

    #[test]
    fn unreachable_supplied_records_are_rejected() {
        let error = SourceModuleGraph::build(
            vec![
                input(id(92, 1), "main.gld", "fn main()->int{return 0}\n"),
                input(id(92, 2), "other.gld", "fn other()->int{return 1}\n"),
            ],
            id(92, 1),
        )
        .unwrap_err();
        assert_eq!(error.code, "E0016");
    }

    #[test]
    fn optimized_frontend_entry_uses_the_same_declaration_contract() {
        let root = id(70, 1);
        let graph = SourceModuleGraph::build(
            vec![input(root, "main.gld", "fn main()->int{return 0}\n")],
            root,
        )
        .unwrap();
        for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
            graph
                .compile(TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier)
                .unwrap();
        }
    }
}
