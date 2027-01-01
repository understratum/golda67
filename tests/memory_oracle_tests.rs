#![forbid(unsafe_code)]
use golda::{ast::*,memory_oracle::{execute,Limits,OracleError},span::Span,stdlib::StdFn};
fn i(n:i64)->SirExpr{SirExpr::Int(n)}
fn v(s:usize)->SirExpr{SirExpr::Var(s)}
fn c(func:StdFn,args:Vec<SirExpr>)->SirExpr{SirExpr::StdCall {func,args}}
fn e(x:SirExpr)->SirStmt{SirStmt::Expr(x)}
fn bind(slot:usize,init:SirExpr)->SirStmt{SirStmt::Let {slot,init}}
fn ret(x:SirExpr)->SirStmt{SirStmt::Return(Some(x))}
fn call(name:&str,args:Vec<SirExpr>)->SirExpr{SirExpr::Call {func_name:name.into(),args}}
fn fun(name:&str,types:Vec<Type>,params:usize,ret_ty:Type,body:Vec<SirStmt>)->SirFunc{
 let locals:Vec<_>=types.into_iter().enumerate().map(|(n,ty)|LocalSlot {name:format!("v{n}"),qword_count:if matches!(ty,Type::Struct(_)){4}else{ty.byte_size(&[]).div_ceil(8).max(1)},ty}).collect();
 SirFunc {name:name.into(),params:locals.iter().take(params).enumerate().map(|(i,l)|(l.name.clone(),l.ty.clone(),i)).collect(),ret_ty,locals,body,is_pure:false,is_async:false,span:Span::new(0,0)}
}
fn p(types:Vec<Type>,body:Vec<SirStmt>)->CompiledProgram{CompiledProgram {funcs:vec![fun("main",types,0,Type::int(),body)],strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}}
fn run(p:&CompiledProgram)->std::result::Result<i64,OracleError>{execute(p,&[],Limits::default()).map(|r|r.return_code)}
fn word()->Type{Type::int()}
fn byte()->Type{Type::BitInt {signed:false,bits:8}}
fn array(n:usize)->Type{Type::Array(Box::new(byte()),n)}
fn view(s:usize,n:i64)->SirExpr{c(StdFn::SliceFromArray,vec![v(s),i(n)])}
fn get(s:SirExpr,index:i64,width:u8)->SirExpr{c(StdFn::SliceGet {elem_size:width,signed:false,bits:width*8,is_f32:false},vec![s,i(index)])}
fn raw(s:SirExpr)->SirExpr{c(StdFn::FatPtrRawPtr,vec![s])}
fn index(slot:usize,n:i64,width:usize)->SirExpr{SirExpr::Index {base_slot:slot,idx:Box::new(i(n)),elem_size:width}}
fn invalid(p:&CompiledProgram,reason:&str){match run(p){Err(OracleError::Invalid(s))=>assert!(s.contains(reason),"expected {reason}, got {s}"),r=>panic!("expected invalid {reason}, got {r:?}")}}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
fn native(p:&CompiledProgram,expected:i64,label:&str){
 use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicUsize,Ordering}};
 static NEXT:AtomicUsize=AtomicUsize::new(0);
 let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary(p,TargetOs::LinuxX86_64).unwrap();
 let dir=std::env::temp_dir().join(format!("golda_mem_oracle_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir_all(&dir).unwrap();let path=dir.join("test");std::fs::write(&path,bytes).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
 let mut status=None;'golda_spawn_14: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))) {
Ok(out)=>{status=Some(out.status);break 'golda_spawn_14},Err(e)=>panic!("{e}")
    }
}
 std::fs::remove_dir_all(dir).unwrap();assert_eq!(status.unwrap().code(),Some(expected.rem_euclid(256) as i32),"{label}");
}
fn source_all_tiers(source:&str,expected:i64,label:&str){
 for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3]{
  let q=golda::compile_to_sir_with_tier(source,tier).unwrap_or_else(|e|panic!("{label} {tier:?}: {}",e));
  assert_eq!(run(&q),Ok(expected),"{label} {tier:?}");
  #[cfg(all(target_os="linux",target_arch="x86_64"))]native(&q,expected,label);
 }
}
#[test]
fn concrete_bytes_do_not_read_initialized_sibling_or_padding(){
 for n in [1,3,7,8,9,63,64,65,129]{for written in [0,n-1]{for read in [0,n-1]{
  let q=p(vec![array(n)],vec![SirStmt::IndexAssign {base_slot:0,idx:i(written as i64),val:i(42)},ret(index(0,read as i64,1))]);
  if written==read{assert_eq!(run(&q),Ok(42));}else{invalid(&q,"uninitialized");}
 }}}
 let mut q=p(vec![array(1)],vec![ret(index(0,1,1))]);q.funcs[0].locals[0].qword_count=8;invalid(&q,"out of bounds");
}
#[test]
fn indirect_and_direct_bytes_share_the_same_concrete_storage(){
 for n in [1,3,7,8,9,63,64,65,129]{for read in [0,n-1]{
  let q=p(vec![array(n)],vec![e(c(StdFn::SliceSet {elem_size:1,is_f32:false},vec![view(0,n as i64),i(0),i(42)])),ret(index(0,read as i64,1))]);
  if read==0{assert_eq!(run(&q),Ok(42));}else{invalid(&q,"uninitialized");}
 }}
 let q=p(vec![array(2)],vec![SirStmt::IndexAssign {base_slot:0,idx:i(1),val:i(42)},ret(get(view(0,2),1,1))]);assert_eq!(run(&q),Ok(42));
}
#[test]
fn concrete_oracle_preserves_retired_pointer_identity_in_owner_payload(){
 for replace in [false,true]{
  let mut body=vec![bind(0,c(StdFn::AllocBuf,vec![i(2)])),bind(1,c(StdFn::AllocBuf,vec![i(2)])),e(c(StdFn::BufWrite,vec![v(1),i(0),raw(c(StdFn::SliceFromBuf,vec![v(0),i(2)]))])),e(c(StdFn::FreeBuf,vec![v(0)]))];
  if replace{body.push(bind(0,c(StdFn::AllocBuf,vec![i(2)])));}
  body.push(ret(get(c(StdFn::FatPtrMake,vec![c(StdFn::BufRead,vec![v(1),i(0),i(0)]),i(2)]),0,8)));
  invalid(&p(vec![Type::OwnedBuf,Type::OwnedBuf],body),"retired");
 }
}
#[test]
fn concrete_oracle_rejects_returned_frame_addresses_without_verifier_help(){
 let mut q=p(vec![word()],vec![ret(get(call("escape",vec![]),0,8))]);
 let ro=Type::Slice {elem:Box::new(word()),mutable:false};
 q.funcs.push(fun("escape",vec![Type::Array(Box::new(word()),1)],0,ro,vec![bind(0,SirExpr::ArrayLit {slot:0,elems:vec![i(42)]}),ret(c(StdFn::SliceFromArray,vec![v(0),i(1)]))]));
 invalid(&q,"retired");
}
#[test]
fn concrete_oracle_rejects_forged_expanded_and_fragmented_pointers(){
 invalid(&p(vec![],vec![ret(get(c(StdFn::FatPtrMake,vec![i(4096),i(1)]),0,8))]),"pointer");
 invalid(&p(vec![array(8)],vec![ret(get(c(StdFn::FatPtrMake,vec![raw(view(0,8)),i(9)]),0,1))]),"extent");
 let q=p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![bind(0,c(StdFn::AllocBuf,vec![i(1)])),bind(1,c(StdFn::AllocBuf,vec![i(1)])),e(c(StdFn::BufWrite,vec![v(1),i(0),raw(c(StdFn::SliceFromBuf,vec![v(0),i(1)]))])),ret(get(c(StdFn::SliceFromBuf,vec![v(1),i(1)]),0,1))]);invalid(&q,"partial load");
}
#[test]
fn limits_and_unsupported_never_look_like_successful_execution(){
 let q=p(vec![],vec![ret(i(42))]);assert_eq!(execute(&q,&[],Limits {steps:0,..Limits::default()}),Err(OracleError::FuelExhausted));
 let q=p(vec![array(129)],vec![ret(i(42))]);assert_eq!(execute(&q,&[],Limits {bytes:8,..Limits::default()}),Err(OracleError::ResourceLimit));
 let q=p(vec![],vec![ret(c(StdFn::GetPid,vec![]))]);assert!(matches!(run(&q),Err(OracleError::Unsupported(_))));
}
#[test]
fn concrete_memory_call_abi_agrees_with_native_for_packed_arrays_and_many_lanes(){
 source_all_tiers(r#"
struct Packet {flag:bool,x:int,y:float,text:str}
fn make(x:int)->Packet {return Packet::{flag:true,x:x,y:2.0,text:"abc"}}
fn packed(a:[u8;9],b:[u16;3],p:Packet,x:int,y:int,z:int)->int {
 return a[8]+b[2]+p.x+float_to_int(p.y)+p.text.len()+x+y+z
}
fn main()->int {
 let a:[u8;9]=[1,2,3,4,5,6,7,8,9]
 let b:[u16;3]=[10,11,12]
 return packed(black_box(a),black_box(b),make(black_box(7)),1,3,5)
}
"#,42,"packed_many_lanes");
}
#[test]
fn concrete_sret_views_and_recursive_owner_moves_agree_with_native(){
 source_all_tiers(r#"
struct Packet {x:int,text:str}
fn packet(s:str,n:int)->Packet {if n==0 {return Packet::{x:37,text:s}} return packet(s,n-1)}
fn transfer(b:OwnedBuf,n:int)->OwnedBuf {if n==0 {return b} return transfer(b,n-1)}
fn main()->int {
 let b=alloc_buf(2)
 buf_write(b,1,black_box(2))
 let moved=transfer(b,black_box(5))
 let p=packet(black_box("abc"),black_box(3))
 let answer=buf_read(moved,1,0)+p.x+p.text.len()
 free_buf(moved)
 return answer
}
"#,42,"recursive_views");
}
#[test]
fn concrete_byte_helpers_and_guarded_effect_order_agree_with_native(){
 source_all_tiers(r#"
struct Boxed {value:int}
fn step(s:&mut[int])->Boxed {s[0]=s[0]+1
 return Boxed::{value:2}}
fn write(s:&mut[u8],i:int)->int {s[i]=u8(39)
 return 0}
fn main()->int {
 let mut a=[0]
 let mut b:[u8;3]=[0,0,0]
 write(&mut b,1)
 let x=black_box(false) and (step(&mut a).value==2)
 let result=a[0]+step(&mut a).value
 return result+b[1]+1
}
"#,42,"guarded_bytes");
}
#[test]
fn sret_schema_and_total_initialization_are_checked_by_concrete_storage(){
 let schema=StructDef {name:"S".into(),fields:vec![("x".into(),word()),("y".into(),word())],span:Span::new(0,0)};
 for missing in [false,true]{
  let mut q=p(vec![Type::Struct("S".into())],vec![e(call("writer",vec![c(StdFn::SretBorrow,vec![v(0)])])),ret(SirExpr::FieldLoad {base_slot:0,offset_slots:1})]);q.structs.push(schema.clone());
  let mut body=vec![e(c(StdFn::SretStore {field:0},vec![v(0),i(7)]))];if !missing{body.push(e(c(StdFn::SretStore {field:1},vec![v(0),i(42)])));}body.push(ret(i(0)));
  q.funcs.push(fun("writer",vec![Type::Sret("S".into())],1,word(),body));
  if missing{invalid(&q,"uninitialized");}else{assert_eq!(run(&q),Ok(42));}
  q.funcs[1].params[0].1=Type::Sret("Other".into());q.funcs[1].locals[0].ty=Type::Sret("Other".into());invalid(&q,"schema");
 }
}
#[test]
fn concrete_owner_transfer_retires_old_borrows_without_freeing_the_allocation(){
 let ro=Type::Slice {elem:Box::new(word()),mutable:false};
 for stale in [false,true]{
  let body=vec![bind(0,c(StdFn::AllocBuf,vec![i(1)])),bind(1,c(StdFn::SliceFromBuf,vec![v(0),i(1)])),bind(2,v(0)),bind(3,if stale{get(v(1),0,8)}else{c(StdFn::BufRead,vec![v(2),i(0),i(99)])}),e(c(StdFn::FreeBuf,vec![v(2)])),ret(v(3))];
  let q=p(vec![Type::OwnedBuf,ro.clone(),Type::OwnedBuf,word()],body);
  if stale{invalid(&q,"retired");}else{assert_eq!(run(&q),Ok(0));}
 }
}
#[test]
fn independent_resource_states_preserve_dma_kind_and_consumption(){
 let q=p(vec![Type::DmaBuf,Type::DmaInFlight,Type::DmaBuf],vec![bind(0,c(StdFn::DmaAlloc,vec![i(1)])),bind(1,c(StdFn::DmaSubmit,vec![v(0)])),bind(2,c(StdFn::DmaComplete,vec![v(1)])),e(c(StdFn::DmaFree,vec![v(2)])),ret(i(42))]);assert_eq!(run(&q),Ok(42));
 let mut forged=q.clone();forged.funcs[0].body[3]=e(c(StdFn::FreeBuf,vec![v(2)]));invalid(&forged,"kind");
 let q=p(vec![Type::OwnedBuf],vec![bind(0,c(StdFn::DmaAlloc,vec![i(1)])),ret(i(0))]);invalid(&q,"schema");
 let q=p(vec![Type::OwnedBuf],vec![bind(0,c(StdFn::AllocBuf,vec![i(1)])),e(c(StdFn::FreeBuf,vec![v(0)])),e(c(StdFn::FreeBuf,vec![v(0)])),ret(i(0))]);invalid(&q,"retired");
}
#[test]
fn independent_view_storage_checks_do_not_allow_type_or_mutability_erasure(){
 let mut q=p(vec![array(8),Type::Slice {elem:Box::new(word()),mutable:false}],vec![bind(0,SirExpr::ArrayRepeat {slot:0,val:Box::new(i(0)),len:8}),bind(1,c(StdFn::FatPtrMake,vec![raw(view(0,8)),i(1)])),ret(i(0))]);invalid(&q,"encoding");
 q.funcs[0].locals[1].ty=Type::Slice {elem:Box::new(byte()),mutable:false};assert_eq!(run(&q),Ok(0));
 q.funcs[0].locals.push(LocalSlot {name:"mutable".into(),ty:Type::Slice {elem:Box::new(byte()),mutable:true},qword_count:2});q.funcs[0].body.insert(2,bind(2,v(1)));invalid(&q,"immutable");
}
#[test]
fn concrete_exit_does_not_silently_accept_leaked_linear_allocations(){
 invalid(&p(vec![Type::OwnedBuf],vec![bind(0,c(StdFn::AllocBuf,vec![i(1)])),ret(i(42))]),"live heap");
}

#[path = "support/spawn.rs"]
mod spawn;

/// P8: TryResizeBuf reaches the concrete oracle as its named
/// Unsupported intrinsic (no silent resize fabricating a new
/// generation, no stale view kept alive) -- exact text subset.
#[test]
fn p8_try_resize_buf_unsupported_text() {
 let q = p(vec![Type::OwnedBuf, Type::Slice { elem: Box::new(word()), mutable: true }], vec![
  bind(0, c(StdFn::AllocBuf, vec![i(3)])),
  bind(1, c(StdFn::SliceFromBuf, vec![v(0), i(3)])),
  bind(0, c(StdFn::TryResizeBuf, vec![v(0), i(6)])),
  ret(v(0)),
 ]);
 match run(&q) {
  Err(OracleError::Unsupported(t)) => {
   assert!(t.contains("TryResizeBuf"), "resize text: {t}");
   assert!(t.contains("intrinsic TryResizeBuf"), "resize text: {t}");
  }
  other => panic!("expected Unsupported(TryResizeBuf), got {other:?}"),
 }
}

/// P8: subslice-only use-after-free is Invalid(retired) in the
/// concrete oracle -- the text counterpart of the reference/VM
/// Type pins in evaluator_semantics (p8_uaf_subslice_only).
#[test]
fn p8_uaf_subslice_only_retired() {
 let q = p(vec![Type::OwnedBuf, Type::Slice { elem: Box::new(word()), mutable: true }, Type::Slice { elem: Box::new(word()), mutable: true }], vec![
  bind(0, c(StdFn::AllocBuf, vec![i(3)])),
  bind(1, c(StdFn::SliceFromBuf, vec![v(0), i(3)])),
  e(c(StdFn::FreeBuf, vec![v(0)])),
  bind(2, c(StdFn::SliceSubslice { elem_size: 8 }, vec![v(1), i(1), i(3)])),
  ret(v(2)),
 ]);
 invalid(&q, "retired");
}

/// R1/C2: alloc extent overflow is the ResourceLimit class (was
/// Invalid("allocation extent overflow")) -- aligns with
/// reference/VM EvalError::ResourceLimit for AllocBuf(i64::MAX).
#[test]
fn r1_alloc_extent_overflow_is_resource_limit() {
 let q = p(vec![Type::OwnedBuf], vec![
  bind(0, c(StdFn::AllocBuf, vec![i(i64::MAX)])),
  ret(i(0)),
 ]);
 match run(&q) {
  Err(OracleError::ResourceLimit) => {}
  other => panic!("expected ResourceLimit, got {other:?}"),
 }
}

/// R1/C2: cumulative bytes are total-ever (freeing does not
/// refund -- mirrors reference HeapState R1 cap): second 600k
/// alloc after freeing the first still trips the 8MiB budget.
#[test]
fn r1_cumulative_budget_no_refund() {
 let q = p(vec![Type::OwnedBuf, Type::OwnedBuf], vec![
  bind(0, c(StdFn::AllocBuf, vec![i(600_000)])),
  e(c(StdFn::FreeBuf, vec![v(0)])),
  bind(1, c(StdFn::AllocBuf, vec![i(600_000)])),
  ret(i(0)),
 ]);
 match run(&q) {
  Err(OracleError::ResourceLimit) => {}
  other => panic!("expected ResourceLimit, got {other:?}"),
 }
}

/// R1/C5: a host primitive the concrete oracle does not model
/// is its named Unsupported intrinsic, never a fabricated
/// value (spot text; full matrix in evaluator_semantics_tests).
#[test]
fn r1_host_getpid_unsupported_text() {
 let q = p(vec![word()], vec![ret(c(StdFn::GetPid, vec![]))]);
 match run(&q) {
  Err(OracleError::Unsupported(t)) => assert!(t.contains("intrinsic GetPid"), "host text: {t}"),
  other => panic!("expected Unsupported(GetPid), got {other:?}"),
 }
}

/// R1/C2: deep statement nesting is ResourceLimit (was:
/// unbounded body() recursion -- 100k-deep nesting aborted
/// the host process with SIGABRT in the probe).
#[test]
fn r1_deep_block_is_resource_limit() {
 let mut body = vec![ret(i(42))];
 for _ in 0..300 {
  body = vec![SirStmt::If { cond: SirExpr::Bool(true), then_body: body, else_body: Vec::new() }];
 }
 let q = p(vec![word()], body);
 match run(&q) {
  Err(OracleError::ResourceLimit) => {}
  other => panic!("expected ResourceLimit, got {other:?}"),
 }
}

/// Agent-4/C5: runtime mulhi/umulhi spec values in the concrete
/// oracle (was Unsupported("intrinsic MulHi64")). Spot pairs;
/// full 121-pair parity vs native/spec is pinned in
/// evaluator_semantics_tests::r1_mulhi_runtime_parity.
#[test]
fn r1_mulhi_runtime_spot_pairs() {
 let spec_s = |a: i64, b: i64| ((a as i128 * b as i128) >> 64) as i64;
 let spec_u = |a: i64, b: i64| (((a as u64 as u128) * (b as u64 as u128)) >> 64) as u64 as i64;
 for (a, b) in [(i64::MIN, i64::MAX), (-1, -1), (1 << 32, 1 << 32), (3_037_000_499, 3_037_000_499), (0, i64::MIN)] {
  let qs = p(vec![word(), word()], vec![
   bind(0, i(a)), bind(1, i(b)),
   ret(c(StdFn::MulHi64, vec![v(0), v(1)])),
  ]);
  assert_eq!(run(&qs), Ok(spec_s(a, b)), "mulhi({a},{b})");
  let qu = p(vec![word(), word()], vec![
   bind(0, i(a)), bind(1, i(b)),
   ret(c(StdFn::UMulHi64, vec![v(0), v(1)])),
  ]);
  assert_eq!(run(&qu), Ok(spec_u(a, b)), "umulhi({a},{b})");
 }
}

/// Agent-4/C5 arity actuals in memory: missing operand is
/// Invalid("intrinsic arity") (get(i) on the evaluated arg
/// stack); extra operands are ignored (prefix convention of
/// the intrinsic dispatch -- reference/VM are strict Arity,
/// pinned in evaluator_semantics).
#[test]
fn r1_mulhi_arity_actuals() {
 let q1 = p(vec![word()], vec![ret(c(StdFn::MulHi64, vec![i(5)]))]);
 invalid(&q1, "intrinsic arity");
 let q3 = p(vec![word()], vec![ret(c(StdFn::UMulHi64, vec![i(-1), i(-1), i(7)]))]);
 assert_eq!(run(&q3), Ok(-2), "umulhi(-1,-1) prefix ignores extra arg");
}
