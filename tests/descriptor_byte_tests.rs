#![forbid(unsafe_code)]
use golda::{ast::*,sir_verify::verify_program,span::Span,stdlib::StdFn};
fn i(n:i64)->SirExpr {SirExpr::Int(n)}
fn v(s:usize)->SirExpr {SirExpr::Var(s)}
fn c(func:StdFn,args:Vec<SirExpr>)->SirExpr {SirExpr::StdCall {func,args}}
fn e(expr:SirExpr)->SirStmt {SirStmt::Expr(expr)}
fn bind(slot:usize,init:SirExpr)->SirStmt {SirStmt::Let {slot,init}}
fn ret(expr:SirExpr)->SirStmt {SirStmt::Return(Some(expr))}
fn array(elem:Type,len:usize)->Type {Type::Array(Box::new(elem),len)}
fn slice(elem:Type,mutable:bool)->Type {Type::Slice {elem:Box::new(elem),mutable}}
fn bytes()->Type {Type::BitInt {signed:false,bits:8}}
fn p(types:Vec<Type>,body:Vec<SirStmt>)->CompiledProgram {
    let locals=types.into_iter().enumerate().map(|(s,ty)|{let size=ty.byte_size(&[]);LocalSlot {name:format!("v{s}"),ty,qword_count:size.div_ceil(8).max(1)}}).collect();
    CompiledProgram {funcs:vec![SirFunc {name:"main".into(),params:vec![],ret_ty:Type::int(),is_pure:false,is_async:false,locals,body,span:Span::new(0,0)}],strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}
}
fn raw(view:SirExpr)->SirExpr {c(StdFn::FatPtrRawPtr,vec![view])}
fn pack(ptr:SirExpr,len:SirExpr)->SirExpr {c(StdFn::FatPtrMake,vec![ptr,len])}
fn len(view:SirExpr)->SirExpr {c(StdFn::SliceLen,vec![view])}
fn view(slot:usize,n:i64)->SirExpr {c(StdFn::SliceFromArray,vec![v(slot),i(n)])}
fn init(slot:usize,n:usize)->SirStmt {bind(slot,SirExpr::ArrayRepeat {slot,val:Box::new(i(0)),len:n})}
fn good(p:&CompiledProgram) {verify_program(p).unwrap();}
fn bad(p:&CompiledProgram,part:&str) {let err=verify_program(p).expect_err("invalid descriptor accepted");assert_eq!(err.code,"E0901");assert!(err.title.contains(part),"{} (expected {part})",err.title);}
#[test]
fn raw_alias_repack_cannot_expand_initialized_array_extent() {
    for count in -1..5 {
        let p=p(vec![array(bytes(),2),Type::int()],vec![init(0,2),bind(1,raw(view(0,2))),ret(len(pack(v(1),i(count))))]);
        if (0..=2).contains(&count) {good(&p)} else {bad(&p,"descriptor")}
    }
}
#[test]
fn raw_packing_does_not_erase_stride_or_integer_encoding() {
    let load=|size,signed,bits|c(StdFn::SliceGet {elem_size:size,signed,bits,is_f32:false},vec![pack(raw(view(0,2)),i(2)),i(0)]);
    let base=|expr|p(vec![array(Type::BitInt {signed:true,bits:23},2)],vec![init(0,2),ret(expr)]);
    good(&base(load(4,true,23)));
    for expr in [load(8,true,64),load(4,false,23),load(4,true,24)] {bad(&base(expr),"descriptor");}
}
fn borrowed_repack(mutable:bool,target_mutable:bool,matching_len:bool)->CompiledProgram {
    let ty=slice(Type::int(),mutable);
    let mut p=p(vec![ty.clone(),Type::int(),Type::int()],vec![bind(1,raw(v(0))),bind(2,c(StdFn::FatPtrRawLen,vec![v(0)])),ret(pack(v(1),if matching_len {v(2)} else {i(1)}))]);
    p.funcs[0].params.push(("s".into(),ty,0));p.funcs[0].ret_ty=slice(Type::int(),target_mutable);p
}
#[test]
fn descriptor_repack_preserves_readonly_and_length_snapshot_identity() {
    good(&borrowed_repack(false,false,true));good(&borrowed_repack(true,false,true));
    bad(&borrowed_repack(false,true,true),"readonly descriptor");
    bad(&borrowed_repack(false,false,false),"byte extent");
}
#[test]
fn known_descriptor_is_checked_at_erased_call_argument_boundary() {
    let mut p=borrowed_repack(false,false,true);p.funcs[0].ret_ty=Type::int();
    p.funcs[0].body.pop();p.funcs[0].body.push(ret(SirExpr::Call {func_name:"writer".into(),args:vec![pack(v(1),v(2))]}));
    let mut helper=borrowed_repack(true,true,true).funcs.remove(0);helper.name="writer".into();helper.ret_ty=Type::int();helper.body=vec![ret(i(0))];p.funcs.push(helper);
    bad(&p,"readonly descriptor");
}
#[test]
fn readonly_string_pointer_cannot_be_laundered_into_a_store() {
    let mut p=p(vec![],vec![e(c(StdFn::SliceSet {elem_size:1,is_f32:false},vec![pack(raw(SirExpr::StrId(0)),i(2)),i(0),i(65)])),ret(i(0))]);
    p.strings.push("ok".into());bad(&p,"readonly descriptor");
}
#[test]
fn subslice_repack_excludes_parent_bytes_and_frame_padding() {
    let sub=c(StdFn::SliceSubslice {elem_size:1},vec![view(0,3),i(1),i(2)]);
    for n in [0,1,2,7,8] {
        let p=p(vec![array(bytes(),3)],vec![init(0,3),ret(len(pack(raw(sub.clone()),i(n))))]);
        if n<=1 {good(&p)} else {bad(&p,"byte extent");}
    }
}
#[test]
fn packed_heap_binding_shrinks_reserved_qword_extent_to_logical_bytes() {
    let mut body=vec![bind(0,c(StdFn::AllocBuf,vec![i(1)])),bind(1,c(StdFn::SliceFromBuf,vec![v(0),i(1)]))];
    body.push(e(len(pack(raw(v(1)),i(2)))));body.push(e(c(StdFn::FreeBuf,vec![v(0)])));body.push(ret(i(0)));
    bad(&p(vec![Type::OwnedBuf,slice(bytes(),true)],body),"byte extent");
}
#[test]
fn raw_pointer_snapshot_does_not_gain_extent_from_later_rebinding() {
    let p=p(vec![array(bytes(),2),array(bytes(),8),slice(bytes(),true),Type::int()],vec![init(0,2),init(1,8),bind(2,view(0,2)),bind(3,raw(v(2))),SirStmt::Assign {slot:2,val:view(1,8)},ret(len(pack(v(3),i(8))))]);
    bad(&p,"byte extent");
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
fn native(p:&CompiledProgram)->(i32,String) {
    use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicUsize,Ordering}};
    static NEXT:AtomicUsize=AtomicUsize::new(0);
    let binary=golda::codegen_x86_64::CodegenX86_64::emit_binary(p,TargetOs::LinuxX86_64).unwrap();
    let dir=std::env::temp_dir().join(format!("golda_bytes_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir_all(&dir).unwrap();let path=dir.join("test");std::fs::write(&path,binary).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut result=None;'golda_spawn_2: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path)))  {

        Ok(r)=>{result=Some(r);break 'golda_spawn_2;},Err(e)=>panic!("{e}"),

    }
}
    let _=std::fs::remove_dir_all(dir);let out=result.unwrap();(out.status.code().unwrap_or(-1),String::from_utf8(out.stdout).unwrap())
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_allocation_rejects_negative_overflow_exhaustion_before_touching_memory() {
    for allocator in [StdFn::AllocBuf,StdFn::DmaAlloc] {
        let (ty,free)=if allocator==StdFn::AllocBuf {(Type::OwnedBuf,StdFn::FreeBuf)} else {(Type::DmaBuf,StdFn::DmaFree)};
        for size in [-1,i64::MIN,i64::MAX,1i64<<60].into_iter().chain((allocator==StdFn::DmaAlloc).then_some(1_048_576)) {
            let p=p(vec![ty.clone()],vec![bind(0,c(allocator,vec![i(size)])),e(c(free,vec![v(0)])),ret(i(0))]);assert_eq!(native(&p).0,103,"{allocator:?} {size}");
        }
        let fits=if allocator==StdFn::AllocBuf {1_048_063} else {1_048_055};
        let read=if allocator==StdFn::AllocBuf {StdFn::BufRead} else {StdFn::DmaRead};
        let exact=p(vec![ty.clone(),Type::int()],vec![bind(0,c(allocator,vec![i(fits)])),bind(1,c(read,vec![v(0),i(fits-1),i(-1)])),e(c(free,vec![v(0)])),ret(v(1))]);assert_eq!(native(&exact).0,0);
        // Linux OwnedBuf unmaps storage; DMA retains the bounded legacy arena.
        let p=p(vec![ty],vec![bind(0,c(allocator,vec![i(600_000)])),e(c(free,vec![v(0)])),bind(0,c(allocator,vec![i(600_000)])),e(c(free,vec![v(0)])),ret(i(0))]);assert_eq!(native(&p).0,if allocator==StdFn::AllocBuf{0}else{103});
    }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_heap_view_checks_dynamic_count_against_real_allocation() {
    for count in [-1,0,4,5,i64::MAX] {
        let p=p(vec![Type::OwnedBuf,slice(Type::int(),true)],vec![bind(0,c(StdFn::AllocBuf,vec![i(4)])),bind(1,c(StdFn::SliceFromBuf,vec![v(0),c(StdFn::BlackBox,vec![i(count)])])),e(c(StdFn::FreeBuf,vec![v(0)])),ret(i(0))]);
        assert_eq!(native(&p).0,if (0..=4).contains(&count) {0} else {102});
    }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_partial_byte_writes_preserve_initialized_neighbours() {
    // Fresh arena payload is zero. A one-byte write must not fabricate a
    // nonzero value in the other seven bytes of the same initialized qword.
    let p=p(vec![Type::OwnedBuf,slice(bytes(),true),Type::int()],vec![
        bind(0,c(StdFn::AllocBuf,vec![i(1)])),bind(1,c(StdFn::SliceFromBuf,vec![v(0),i(1)])),
        e(c(StdFn::SliceSet {elem_size:1,is_f32:false},vec![v(1),i(0),i(85)])),
        bind(2,c(StdFn::BufRead,vec![v(0),i(0),i(-1)])),e(c(StdFn::FreeBuf,vec![v(0)])),ret(v(2)),
    ]);assert_eq!(native(&p).0,85);
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_fresh_qwords_are_initialized_and_dma_data_is_usable() {
    for (alloc,read,write,free,ty) in [(StdFn::AllocBuf,StdFn::BufRead,StdFn::BufWrite,StdFn::FreeBuf,Type::OwnedBuf),(StdFn::DmaAlloc,StdFn::DmaRead,StdFn::DmaWrite,StdFn::DmaFree,Type::DmaBuf)] {
        let p=p(vec![ty,Type::int()],vec![bind(0,c(alloc,vec![i(2)])),e(c(StdFn::Println,vec![i(0),c(read,vec![v(0),i(1),i(-1)])])),e(c(write,vec![v(0),i(1),i(31)])),bind(1,c(read,vec![v(0),i(1),i(-1)])),e(c(free,vec![v(0)])),ret(v(1))]);assert_eq!(native(&p),(31,"0\n".into()));
    }
}

#[test]
fn cfg_descriptor_merge_preserves_the_smallest_proven_extent() {
    for count in [2,8] {
        let p=p(vec![array(bytes(),2),array(bytes(),8),slice(bytes(),true)],vec![init(0,2),init(1,8),
            SirStmt::If {cond:SirExpr::Bool(true),then_body:vec![bind(2,view(0,2))],else_body:vec![bind(2,view(1,8))]},ret(len(pack(raw(v(2)),i(count))))]);
        if count==2 {good(&p)} else {bad(&p,"byte extent")}
    }
    let p=p(vec![array(bytes(),2),array(Type::int(),2),Type::int()],vec![init(0,2),init(1,2),
        SirStmt::If {cond:SirExpr::Bool(true),then_body:vec![bind(2,raw(view(0,2)))],else_body:vec![bind(2,raw(view(1,2)))]},ret(len(pack(v(2),i(1))))]);
    bad(&p,"conflicting pointer descriptor");
}

#[test]
fn guarded_pointer_length_pairs_are_correlated_not_cross_product() {
    for (swapped,different_guard) in [(false,false),(true,false),(false,true)] {
        let choose=|cond,a,b|SirExpr::Select {cond:Box::new(cond),then_val:Box::new(a),else_val:Box::new(b)};
        let ptr=choose(v(0),raw(SirExpr::StrId(0)),raw(SirExpr::StrId(1)));
        let guard=if different_guard {c(StdFn::BlackBox,vec![v(0)])} else {v(0)};
        let length=choose(guard,c(StdFn::FatPtrRawLen,vec![SirExpr::StrId(usize::from(swapped))]),c(StdFn::FatPtrRawLen,vec![SirExpr::StrId(usize::from(!swapped))]));
        let mut p=p(vec![Type::Bool],vec![ret(len(pack(ptr,length)))]);p.strings=vec!["x".into(),"long".into()];p.funcs[0].params.push(("condition".into(),Type::Bool,0));
        if swapped||different_guard {bad(&p,"descriptor");} else {good(&p);}
    }
}

#[test]
fn checked_pointer_offsets_reduce_extent_and_preserve_alignment() {
    let add=|offset|SirExpr::Binary {op:BinOp::Add,lhs:Box::new(raw(view(0,4))),rhs:Box::new(i(offset)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()};
    for (offset,count,valid) in [(8,3,true),(8,4,false),(0,4,true),(32,0,true),(32,1,false),(1,1,false),(-8,1,false),(40,0,false)] {
        let p=p(vec![array(Type::int(),4)],vec![init(0,4),ret(len(pack(add(offset),i(count))))]);
        if valid {good(&p)} else {bad(&p,"descriptor")}
    }
    let forged=SirExpr::Binary {op:BinOp::BitXor,lhs:Box::new(raw(view(0,4))),rhs:Box::new(i(4096)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()};
    bad(&p(vec![array(Type::int(),4)],vec![init(0,4),ret(len(pack(forged,i(1))))]),"checked byte descriptor");
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_atomic_bounds_skip_the_entire_locked_instruction() {
    for index in [-1,0,1,i64::MAX] {
        for op in [StdFn::AtomicLoad,StdFn::AtomicStore,StdFn::AtomicFetchAdd,StdFn::AtomicCas] {
            let mut args=vec![v(0),i(index)];
            if op!=StdFn::AtomicLoad {args.push(i(7));}
            if op==StdFn::AtomicCas {args.push(i(9));}
            let mut body=vec![bind(0,c(StdFn::AllocBuf,vec![i(1)])),e(c(op,args))];
            body.push(bind(1,c(StdFn::BufRead,vec![v(0),i(0),i(-1)])));
            body.push(e(c(StdFn::FreeBuf,vec![v(0)])));body.push(ret(v(1)));
            let expected=if index==0&&matches!(op,StdFn::AtomicStore|StdFn::AtomicFetchAdd) {7}else{0};
            assert_eq!(native(&p(vec![Type::OwnedBuf,Type::int()],body)).0,expected,"{op:?} at {index}");
        }
    }
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_copy_fill_clamp_ranges_without_touching_adjacent_allocations() {
    for (offset,count) in [(-1,3),(0,3),(1,3),(2,3),(i64::MAX,i64::MAX),(0,-1),(0,i64::MAX)] {
        let body=vec![bind(0,c(StdFn::AllocBuf,vec![i(2)])),bind(1,c(StdFn::AllocBuf,vec![i(2)])),
            e(c(StdFn::BufFill,vec![v(0),i(offset),i(count),i(11)])),
            e(c(StdFn::BufCopy,vec![v(1),i(offset),v(0),i(0),i(count)])),
            bind(2,c(StdFn::BufRead,vec![v(1),i(0),i(-1)])),
            e(c(StdFn::AssertEq,vec![c(StdFn::BufLen,vec![v(1)]),i(2)])),
            e(c(StdFn::AssertEq,vec![c(StdFn::BufLen,vec![v(0)]),i(2)])),
            e(c(StdFn::FreeBuf,vec![v(0)])),e(c(StdFn::FreeBuf,vec![v(1)])),ret(v(2))];
        assert_eq!(native(&p(vec![Type::OwnedBuf,Type::OwnedBuf,Type::int()],body)).0,if offset==0&&count>0 {11}else{0},"offset {offset}, count {count}");
    }
}

#[test]
fn numeric_addresses_cannot_manufacture_nonempty_descriptors() {
    good(&p(vec![],vec![ret(len(pack(i(0),i(0))))]));
    for (pointer,count) in [(0,1),(1,0),(4096,1),(-1,0)] {
        bad(&p(vec![],vec![ret(len(pack(i(pointer),i(count))))]),"resolved object descriptor");
    }
    let fabricated=SirExpr::Binary {op:BinOp::Add,lhs:Box::new(i(4096)),rhs:Box::new(i(8)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()};
    bad(&p(vec![],vec![ret(len(pack(fabricated,i(1))))]),"resolved object descriptor");
    bad(&p(vec![],vec![ret(len(pack(raw(pack(i(0),i(0))),i(1))))]),"byte extent");
}

#[test]
fn dynamic_heap_view_cannot_claim_elements_larger_than_reserved_qwords() {
    let mut q=p(vec![Type::int(),Type::OwnedBuf,slice(array(Type::int(),2),true)],vec![bind(1,c(StdFn::AllocBuf,vec![v(0)])),bind(2,c(StdFn::SliceFromBuf,vec![v(1),v(0)])),e(c(StdFn::FreeBuf,vec![v(1)])),ret(i(0))]);
    q.funcs[0].params.push(("n".into(),Type::int(),0));bad(&q,"qword reservation");
}

#[test]
fn string_boundary_shrinks_opaque_heap_reservation_to_byte_extent() {
    let q=p(vec![Type::OwnedBuf,Type::Str],vec![bind(0,c(StdFn::AllocBuf,vec![i(1)])),bind(1,pack(raw(c(StdFn::SliceFromBuf,vec![v(0),i(1)])),i(1))),e(len(pack(raw(v(1)),i(2)))),e(c(StdFn::FreeBuf,vec![v(0)])),ret(i(0))]);
    bad(&q,"byte extent");
}

#[path = "support/spawn.rs"]
mod spawn;
