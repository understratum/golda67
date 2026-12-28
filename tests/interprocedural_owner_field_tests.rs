#![forbid(unsafe_code)]
use golda::{ast::*,sir_verify::verify_program,span::Span,stdlib::StdFn};
fn i(n:i64)->SirExpr{SirExpr::Int(n)}
fn v(s:usize)->SirExpr{SirExpr::Var(s)}
fn c(func:StdFn,args:Vec<SirExpr>)->SirExpr{SirExpr::StdCall {func,args}}
fn e(x:SirExpr)->SirStmt{SirStmt::Expr(x)}
fn bind(slot:usize,init:SirExpr)->SirStmt{SirStmt::Let {slot,init}}
fn ret(x:SirExpr)->SirStmt{SirStmt::Return(Some(x))}
fn bin(op:BinOp,a:SirExpr,b:SirExpr)->SirExpr{SirExpr::Binary {op,lhs:Box::new(a),rhs:Box::new(b),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()}}
fn call(name:&str,args:Vec<SirExpr>)->SirExpr{SirExpr::Call {func_name:name.into(),args}}
fn slice()->Type{Type::Slice {elem:Box::new(Type::int()),mutable:true}}
fn alloc()->SirExpr{c(StdFn::AllocBuf,vec![i(2)])}
fn view(s:usize)->SirExpr{c(StdFn::SliceFromBuf,vec![v(s),i(2)])}
fn raw(s:usize)->SirExpr{c(StdFn::FatPtrRawPtr,vec![view(s)])}
fn free(s:usize)->SirStmt{e(c(StdFn::FreeBuf,vec![v(s)]))}
fn put(s:usize,index:i64,value:SirExpr)->SirStmt{e(c(StdFn::BufWrite,vec![v(s),i(index),value]))}
fn get(s:SirExpr,index:SirExpr)->SirExpr{c(StdFn::SliceGet {elem_size:8,signed:true,bits:64,is_f32:false},vec![s,index])}
fn f(name:&str,types:Vec<Type>,params:usize,ret_ty:Type,body:Vec<SirStmt>)->SirFunc{
    let locals:Vec<_>=types.into_iter().enumerate().map(|(slot,ty)|LocalSlot {name:format!("v{slot}"),qword_count:ty.byte_size(&[]).div_ceil(8).max(1),ty}).collect();
    SirFunc {name:name.into(),params:locals.iter().take(params).enumerate().map(|(s,l)|(l.name.clone(),l.ty.clone(),s)).collect(),ret_ty,locals,body,is_pure:false,is_async:false,span:Span::new(0,0)}
}
fn p(types:Vec<Type>,body:Vec<SirStmt>,helpers:Vec<SirFunc>)->CompiledProgram{let mut funcs=vec![f("main",types,0,Type::int(),body)];funcs.extend(helpers);CompiledProgram {funcs,strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}}
fn good(p:&CompiledProgram){verify_program(p).unwrap();}
fn bad(p:&CompiledProgram){assert_eq!(verify_program(p).unwrap_err().code,"E0901");}
#[test]
fn indirect_reader_loads_one_owner_word_not_every_sibling_loan(){
    let read=f("read",vec![slice(),Type::int()],2,Type::int(),vec![ret(get(v(0),v(1)))]);
    for word in 0..2{
        let q=p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![bind(0,alloc()),bind(1,alloc()),put(1,0,raw(0)),put(1,1,i(42)),free(0),e(call("read",vec![view(1),i(word)])),free(1),ret(i(42))],vec![read.clone()]);
        if word==1{good(&q)}else{bad(&q)}
    }
}
#[test]
fn offset_borrow_uses_absolute_owner_word_coordinates(){
    let read=f("read",vec![slice()],1,Type::int(),vec![ret(get(v(0),i(0)))]);
    let last=c(StdFn::SliceSubslice {elem_size:8},vec![view(1),i(1),i(2)]);
    good(&p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![bind(0,alloc()),bind(1,alloc()),put(1,0,raw(0)),free(0),e(call("read",vec![last])),free(1),ret(i(42))],vec![read]));
}
#[test]
fn indirect_writer_does_not_put_a_loan_in_the_adjacent_word(){
    let write=f("write",vec![slice(),Type::int()],2,Type::int(),vec![e(c(StdFn::SliceSet {elem_size:8,is_f32:false},vec![v(0),i(0),v(1)])),ret(i(0))]);
    for word in 0..2{
        let q=p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![bind(0,alloc()),bind(1,alloc()),e(call("write",vec![view(1),raw(0)])),free(0),e(c(StdFn::BufRead,vec![v(1),i(word),i(0)])),free(1),ret(i(42))],vec![write.clone()]);
        if word==1{good(&q)}else{bad(&q)}
    }
}
fn recursive_move()->SirFunc{
    f("move",vec![Type::int(),Type::OwnedBuf],2,Type::OwnedBuf,vec![SirStmt::If {cond:bin(BinOp::Eq,v(0),i(0)),then_body:vec![ret(v(1))],else_body:vec![ret(call("move",vec![bin(BinOp::Sub,v(0),i(1)),v(1)]))]}])
}
#[test]
fn bounded_recursive_owner_move_preserves_live_object_but_not_old_borrows(){
    for depth in [0,1,2,7,16]{
        let q=p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![bind(0,alloc()),bind(1,call("move",vec![i(depth),v(0)])),e(get(view(1),i(0))),free(1),ret(i(42))],vec![recursive_move()]);good(&q);
        let q=p(vec![Type::OwnedBuf,Type::OwnedBuf,slice()],vec![bind(0,alloc()),bind(2,view(0)),bind(1,call("move",vec![i(depth),v(0)])),e(get(v(2),i(0))),free(1),ret(i(42))],vec![recursive_move()]);bad(&q);
    }
}
#[test]
fn recursive_owner_free_invalidates_aliases_stored_in_fields(){
    let destroy=f("destroy",vec![Type::int(),Type::OwnedBuf],2,Type::int(),vec![SirStmt::If {cond:bin(BinOp::Eq,v(0),i(0)),then_body:vec![free(1),ret(i(0))],else_body:vec![ret(call("destroy",vec![bin(BinOp::Sub,v(0),i(1)),v(1)]))]}]);
    for depth in [0,1,7]{
        let q=p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![bind(0,alloc()),bind(1,alloc()),put(1,0,raw(0)),e(call("destroy",vec![i(depth),v(0)])),e(c(StdFn::BufRead,vec![v(1),i(0),i(0)])),free(1),ret(i(0))],vec![destroy.clone()]);bad(&q);
    }
}
#[test]
fn owner_rebinding_does_not_revive_a_stale_field_snapshot(){
    let q=p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![bind(0,alloc()),bind(1,alloc()),put(1,0,raw(0)),free(0),bind(0,alloc()),e(c(StdFn::BufRead,vec![v(1),i(0),i(0)])),free(0),free(1),ret(i(0))],vec![]);bad(&q);
}
#[test]
fn same_recursive_function_keeps_distinct_owner_generations(){
    let q=p(vec![Type::OwnedBuf,Type::OwnedBuf,Type::OwnedBuf,Type::OwnedBuf],vec![bind(0,alloc()),bind(1,alloc()),bind(2,call("move",vec![i(5),v(0)])),bind(3,call("move",vec![i(5),v(1)])),free(2),e(get(view(3),i(1))),free(3),ret(i(42))],vec![recursive_move()]);good(&q);
}
#[test]
fn native_recursive_owner_move_and_typed_output_at_all_tiers(){
    let source=r#"
struct Packet { ok: bool, value: float, text: str }
fn packet(s: str, n: int) -> Packet {
    if n == 0 { return Packet::{ ok: true, value: 2.5, text: s } }
    return packet(s, n - 1)
}
fn transfer(b: OwnedBuf, n: int) -> OwnedBuf {
    if n == 0 { return b }
    return transfer(b, n - 1)
}
fn main() -> int {
    let b = alloc_buf(2)
    buf_write(b, 1, black_box(35))
    let moved = transfer(b, black_box(5))
    let p = packet(black_box("hello"), black_box(3))
    let answer = buf_read(moved, 1, 0) + p.text.len() + float_to_int(p.value)
    free_buf(moved)
    if p.ok { return answer }
    return 1
}
"#;
    for (n,tier)in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3].into_iter().enumerate(){
        let artifact=golda::compile_source_with_options(source,TargetOs::LinuxX86_64,golda::cpu::CpuFeatures::baseline(),tier,None).unwrap();
        #[cfg(all(unix,target_arch="x86_64"))]{
            use std::{os::unix::fs::PermissionsExt,process::Command};
            let path=std::env::temp_dir().join(format!("golda_owner_sret_{}_{n}",std::process::id()));std::fs::write(&path,&artifact.bytes).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
            let mut result=None;'golda_spawn_9: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))) {
Ok(out)=>{result=Some(out);break 'golda_spawn_9},Err(err)=>panic!("{err}")
    }
}
            std::fs::remove_file(path).unwrap();assert_eq!(result.unwrap().status.code(),Some(42),"tier {tier:?}");
        }
        #[cfg(not(all(unix,target_arch="x86_64")))]let _=(n,artifact);
    }
}
#[test]
fn consuming_owner_helper_reads_only_the_selected_word_and_returns_same_object(){
    let work=f("reader",vec![Type::OwnedBuf,Type::int()],2,Type::OwnedBuf,vec![e(c(StdFn::BufRead,vec![v(0),v(1),i(0)])),ret(v(0))]);
    for word in 0..2{
        let q=p(vec![Type::OwnedBuf,Type::OwnedBuf,Type::OwnedBuf],vec![bind(0,alloc()),bind(1,alloc()),put(1,0,raw(0)),free(0),bind(2,call("reader",vec![v(1),i(word)])),free(2),ret(i(42))],vec![work.clone()]);
        if word==1{good(&q)}else{bad(&q)}
    }
}
#[test]
fn freeing_one_owner_parameter_does_not_retire_an_independent_owner(){
    let work=f("reader",vec![Type::OwnedBuf,Type::OwnedBuf],2,Type::OwnedBuf,vec![free(0),e(c(StdFn::BufRead,vec![v(1),i(0),i(0)])),ret(v(1))]);
    let q=p(vec![Type::OwnedBuf,Type::OwnedBuf,Type::OwnedBuf],vec![bind(0,alloc()),bind(1,alloc()),bind(2,call("reader",vec![v(0),v(1)])),e(get(view(2),i(0))),free(2),ret(i(42))],vec![work]);good(&q);
}
#[test]
fn owner_word_schedules_match_an_independent_two_word_loan_model(){
    // 64 three-store schedules x 2 read words x direct/indirect reader = 256.
    // This boolean model knows neither production descriptors nor plan ops.
    for schedule in 0..64usize{for word in 0..2{for indirect in [false,true]{
        let mut code=schedule;let mut loans=[false;2];let mut body=vec![bind(0,alloc()),bind(1,alloc())];
        for _ in 0..3{let operation=code%4;code/=4;let destination=operation/2;let borrowed=operation%2==1;loans[destination]|=borrowed;body.push(put(1,destination as i64,if borrowed{raw(0)}else{i(42)}));}
        body.push(free(0));
        let helper=f("reader",vec![slice(),Type::int()],2,Type::int(),vec![ret(get(v(0),v(1)))]);
        body.push(e(if indirect{call("reader",vec![view(1),i(word as i64)])}else{c(StdFn::BufRead,vec![v(1),i(word as i64),i(0)])}));body.extend([free(1),ret(i(0))]);
        let q=p(vec![Type::OwnedBuf,Type::OwnedBuf],body,vec![helper]);
        assert_eq!(verify_program(&q).is_ok(),!loans[word],"schedule={schedule}, word={word}, indirect={indirect}");
    }}}
}
fn loan_record()->Type{Type::Struct("LoanRecord".into())}
fn loan_field(slot:usize,index:usize)->SirExpr{SirExpr::FieldLoad {base_slot:slot,offset_slots:index}}
fn loan_record_program(types:Vec<Type>,body:Vec<SirStmt>,helpers:Vec<SirFunc>)->CompiledProgram{
    let mut q=p(types,body,helpers);q.structs.push(StructDef {name:"LoanRecord".into(),fields:vec![("a".into(),Type::int()),("b".into(),Type::int())],span:Span::new(0,0)});
    for f in &mut q.funcs{for l in &mut f.locals{if l.ty==loan_record(){l.qword_count=2;}}}q
}
#[test]
fn helper_local_aggregate_projection_does_not_merge_unrelated_sibling_loans(){
    for field in 0..2{
        let helper=f("project",vec![Type::int(),Type::int(),loan_record()],2,Type::int(),vec![bind(2,SirExpr::StructLit {slot:2,fields:vec![v(0),v(1)]}),ret(loan_field(2,field))]);
        let q=loan_record_program(vec![Type::OwnedBuf,Type::int()],vec![bind(0,alloc()),bind(1,call("project",vec![raw(0),i(42)])),free(0),e(v(1)),ret(i(42))],vec![helper]);
        if field==1{good(&q)}else{bad(&q)}
    }
}
#[test]
fn helper_aggregate_overwrite_cannot_change_a_previous_copy_snapshot(){
    for copied in [false,true]{
        let helper=f("project",vec![Type::int(),loan_record(),loan_record()],1,Type::int(),vec![
            bind(1,SirExpr::StructLit {slot:1,fields:vec![v(0),i(42)]}),bind(2,v(1)),
            SirStmt::FieldAssign {base_slot:1,offset_slots:0,val:i(42)},ret(loan_field(if copied{2}else{1},0))]);
        let q=loan_record_program(vec![Type::OwnedBuf,Type::int()],vec![bind(0,alloc()),bind(1,call("project",vec![raw(0)])),free(0),e(v(1)),ret(i(42))],vec![helper]);
        if copied{bad(&q)}else{good(&q)}
    }
}
#[test]
fn by_value_aggregate_parameter_preserves_independent_field_loans(){
    for field in 0..2{
        let helper=f("project",vec![loan_record()],1,Type::int(),vec![ret(loan_field(0,field))]);
        let q=loan_record_program(vec![Type::OwnedBuf,loan_record(),Type::int()],vec![bind(0,alloc()),bind(1,SirExpr::StructLit {slot:1,fields:vec![raw(0),i(42)]}),bind(2,call("project",vec![v(1)])),free(0),e(v(2)),ret(i(42))],vec![helper]);
        if field==1{good(&q)}else{bad(&q)}
    }
}
#[test]
fn guarded_reader_checks_only_the_executed_word_not_an_inactive_loan(){
    let h=f("read",vec![slice(),Type::Bool],2,Type::int(),vec![SirStmt::If {cond:v(1),then_body:vec![ret(get(v(0),i(0)))],else_body:vec![ret(get(v(0),i(1)))]}]);
    for flag in [false,true]{let q=p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![bind(0,alloc()),bind(1,alloc()),put(1,0,raw(0)),free(0),e(call("read",vec![view(1),SirExpr::Bool(flag)])),free(1),ret(i(0))],vec![h.clone()]);if flag{bad(&q)}else{good(&q)}}
}
#[test]
fn guarded_writer_exports_only_the_executed_field_effect(){
    let h=f("write",vec![slice(),Type::int(),Type::Bool],3,Type::int(),vec![SirStmt::If {cond:v(2),then_body:vec![e(c(StdFn::SliceSet {elem_size:8,is_f32:false},vec![v(0),i(0),v(1)]))],else_body:vec![e(c(StdFn::SliceSet {elem_size:8,is_f32:false},vec![v(0),i(1),v(1)]))]},ret(i(0))]);
    for flag in [false,true]{for word in 0..2{
        let q=p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![bind(0,alloc()),bind(1,alloc()),e(call("write",vec![view(1),raw(0),SirExpr::Bool(flag)])),free(0),e(get(view(1),i(word))),free(1),ret(i(0))],vec![h.clone()]);if word==i64::from(!flag){bad(&q)}else{good(&q)}
    }}
}
fn allocating_helper()->SirFunc{f("make",vec![Type::OwnedBuf],0,Type::OwnedBuf,vec![bind(0,alloc()),put(0,1,i(42)),ret(v(0))])}
#[test]
fn allocating_helper_returns_a_fresh_zero_initialized_per_word_object(){
    let q=p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![bind(0,call("make",vec![])),bind(1,call("make",vec![])),free(0),e(get(view(1),i(1))),free(1),ret(i(0))],vec![allocating_helper()]);good(&q);
}
#[test]
fn helper_allocation_reuse_does_not_revive_a_previous_borrow(){
    let q=p(vec![Type::OwnedBuf,slice(),Type::OwnedBuf],vec![bind(0,call("make",vec![])),bind(1,view(0)),free(0),bind(2,call("make",vec![])),e(get(v(1),i(0))),free(2),ret(i(0))],vec![allocating_helper()]);bad(&q);
}
#[test]
fn replay_allocations_keep_payload_loans_separate_between_words(){
    let h=f("make",vec![Type::int(),Type::OwnedBuf],1,Type::OwnedBuf,vec![bind(1,alloc()),put(1,0,v(0)),ret(v(1))]);
    for word in 0..2{let q=p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![bind(0,alloc()),bind(1,call("make",vec![raw(0)])),free(0),e(get(view(1),i(word))),free(1),ret(i(0))],vec![h.clone()]);if word==0{bad(&q)}else{good(&q)}}
}
#[test]
fn mutual_recursive_payload_fixed_point_cannot_memoize_a_clean_first_unfolding(){
    for borrowed_result in [false,true]{
        let types=vec![slice(),Type::int(),Type::Bool,Type::int()];
        let a=f("a",types.clone(),3,Type::int(),vec![SirStmt::If {cond:v(2),then_body:vec![ret(if borrowed_result{v(1)}else{i(42)})],else_body:vec![bind(3,call("b",vec![v(0),v(1),v(2)])),ret(v(3))]}]);
        let b=f("b",types,3,Type::int(),vec![bind(3,call("a",vec![v(0),v(1),v(2)])),ret(v(3))]);
        let wrapper=f("wrapper",vec![slice(),Type::int(),Type::Bool,Type::int()],3,Type::int(),vec![e(call("a",vec![v(0),v(1),v(2)])),bind(3,call("b",vec![v(0),v(1),v(2)])),ret(v(3))]);
        let mut q=p(vec![Type::OwnedBuf,Type::OwnedBuf,Type::int(),Type::Bool],vec![bind(0,alloc()),bind(1,alloc()),bind(2,call("wrapper",vec![view(1),raw(0),v(3)])),free(0),e(v(2)),free(1),ret(i(0))],vec![a,b,wrapper]);q.funcs[0].params=vec![("flag".into(),Type::Bool,3)];if borrowed_result{bad(&q)}else{good(&q)}
    }
}
#[test]
fn recursive_allocator_preserves_fresh_result_and_per_word_effects(){
    let make=f("make",vec![Type::int(),Type::OwnedBuf],1,Type::OwnedBuf,vec![SirStmt::If {cond:bin(BinOp::Eq,v(0),i(0)),then_body:vec![bind(1,alloc()),put(1,1,i(42)),ret(v(1))],else_body:vec![ret(call("make",vec![bin(BinOp::Sub,v(0),i(1))]))]}]);
    for depth in [0,1,7,16,31,32,33,40,1000]{let q=p(vec![Type::OwnedBuf],vec![bind(0,call("make",vec![i(depth)])),e(get(view(0),i(1))),free(0),ret(i(0))],vec![make.clone()]);good(&q)}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_fresh_allocation_return_and_guarded_owner_transfer_all_tiers(){
    use std::{os::unix::fs::PermissionsExt,process::Command};
    let source=r#"
fn make(n: int) -> OwnedBuf {
    if n == 0 {
        let b=alloc_buf(2)
        buf_write(b,0,40)
        return b
    }
    return make(n-1)
}
fn update(b: OwnedBuf, flag: bool) -> OwnedBuf {
    if flag { buf_write(b,1,2) } else { buf_write(b,1,99) }
    return b
}
fn main() -> int {
    let b=make(black_box(7))
    let c=update(b,black_box(true))
    let result=buf_read(c,0,0)+buf_read(c,1,0)
    free_buf(c)
    return result
}
"#;
    for (index,tier)in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3].into_iter().enumerate(){
        let artifact=golda::compile_source_with_options(source,TargetOs::LinuxX86_64,golda::cpu::CpuFeatures::baseline(),tier,None).unwrap();
        let dir=std::env::temp_dir().join(format!("golda_guarded_alloc_{}_{index}",std::process::id()));std::fs::create_dir_all(&dir).unwrap();let path=dir.join("test");std::fs::write(&path,artifact.bytes).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut output=None;'golda_spawn_10: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))) {
Ok(r)=>{output=Some(r);break 'golda_spawn_10},Err(e)=>panic!("{e}")
    }
}
        std::fs::remove_dir_all(dir).unwrap();assert_eq!(output.unwrap().status.code(),Some(42),"{tier:?}");
    }
}
#[test]
fn recursive_allocator_with_an_unknown_guard_keeps_return_object_identity(){
    let make=f("make",vec![Type::Bool,Type::OwnedBuf],1,Type::OwnedBuf,vec![SirStmt::If {cond:v(0),then_body:vec![bind(1,alloc()),put(1,1,i(42)),ret(v(1))],else_body:vec![ret(call("make",vec![v(0)]))]}]);
    let mut q=p(vec![Type::OwnedBuf,Type::Bool],vec![bind(0,call("make",vec![v(1)])),e(get(view(0),i(1))),free(0),ret(i(0))],vec![make]);q.funcs[0].params=vec![("flag".into(),Type::Bool,1)];good(&q);
}
#[test]
fn recursive_allocated_result_carries_field_loans_through_unknown_guards(){
    let make=f("make",vec![Type::int(),Type::Bool,Type::OwnedBuf],2,Type::OwnedBuf,vec![SirStmt::If {cond:v(1),then_body:vec![bind(2,alloc()),put(2,0,v(0)),ret(v(2))],else_body:vec![ret(call("make",vec![v(0),v(1)]))]}]);
    for word in 0..2{let mut q=p(vec![Type::OwnedBuf,Type::OwnedBuf,Type::Bool],vec![bind(0,alloc()),bind(1,call("make",vec![raw(0),v(2)])),free(0),e(get(view(1),i(word))),free(1),ret(i(0))],vec![make.clone()]);q.funcs[0].params=vec![("flag".into(),Type::Bool,2)];if word==0{bad(&q)}else{good(&q)}}
}

#[path = "support/spawn.rs"]
mod spawn;
