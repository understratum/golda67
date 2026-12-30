//! Independent machine-integer range obligations. Never derives facts from
//! Binary.{lhs,rhs}_iv. Only the sign/divisor claims actually consumed by
//! integer division lowering are obligations; other annotations are hints.
//!
//! Production coverage is deliberately reported, not disguised as a complete
//! P4 certificate: this pass checks the closed scalar call-graph fragment.
//! Aggregate/indirect-memory summaries remain a separate unfinished obligation.
use crate::{ast::*,diag::Diagnostic,stdlib::StdFn,verifier_budget as vb};
use std::collections::{HashMap,HashSet,VecDeque};
type I=Interval;
fn top()->I{I::full_i64()}
fn boolean()->I{I::range(0,1)}
fn subset(a:I,b:I)->bool{a.lo>=b.lo&&a.hi<=b.hi&&(!b.is_non_zero()||a.is_non_zero())}
fn meet(a:I,b:I)->Option<I>{let lo=a.lo.max(b.lo);let hi=a.hi.min(b.hi);let nz=a.is_non_zero()||b.is_non_zero();if lo>hi||(lo==0&&hi==0&&nz){None}else{Some(I {lo,hi,non_zero:nz||lo>0||hi<0})}}
fn declared(t:&Type)->I{match t{Type::Int(i)=>*i,Type::Bool=>boolean(),Type::BitInt {signed:false,bits} if *bits<64=>I::range(0,(1i128<<bits)-1),Type::BitInt {signed:true,bits} if *bits<64=>I::range(-(1i128<<(bits-1)),(1i128<<(bits-1))-1),_=>top()}}
fn absolute(a:I)->I {
    if let Some(n)=a.as_const(){return I::exact(n.wrapping_abs());}
    if a.lo<=i64::MIN as i128{return top();}
    I::range(if a.lo<=0&&a.hi>=0{0}else{a.lo.abs().min(a.hi.abs())},a.lo.abs().max(a.hi.abs()))
}
fn binary(op:BinOp,a:I,b:I)->I{
    use BinOp::*;
    if let (Some(a),Some(b))=(a.as_const(),b.as_const()) {
        let n=match op{Add=>a.wrapping_add(b),Sub=>a.wrapping_sub(b),Mul=>a.wrapping_mul(b),BitAnd=>a&b,BitOr=>a|b,BitXor=>a^b,Shl=>a.wrapping_shl((b as u32)&63),Shr=>a.wrapping_shr((b as u32)&63),Div|SafeDiv=>if b==0||a==i64::MIN&&b == -1{0}else{a/b},Rem=>if b==0||a==i64::MIN&&b == -1{0}else{a%b},Eq=>i64::from(a==b),Ne=>i64::from(a!=b),Lt=>i64::from(a<b),Le=>i64::from(a<=b),Gt=>i64::from(a>b),Ge=>i64::from(a>=b),And=>i64::from(a!=0&&b!=0),Or=>i64::from(a!=0||b!=0)};return I::exact(n);
    }
    match op{
        Add=>a.add(b).clamp_i64(),Sub=>a.sub(b).clamp_i64(),Mul=>a.mul(b).clamp_i64(),BitAnd=>a.bit_and(b),
        Div=>a.div(b).clamp_i64(),SafeDiv=>a.div(b).clamp_i64().join(I::exact(0)),Rem=>a.rem(b).clamp_i64(),
        Shr=>if let Some(n)=b.as_const(){let n=(n as u32)&63;I::range((a.lo as i64>>n) as i128,(a.hi as i64>>n) as i128)}else{top()},
        Shl=>if let Some(n)=b.as_const(){a.mul(I::range(1i128<<((n as u32)&63),1i128<<((n as u32)&63))).clamp_i64()}else{top()},
        Eq if a.hi<b.lo||b.hi<a.lo=>I::exact(0),Ne if a.hi<b.lo||b.hi<a.lo=>I::exact(1),
        Lt if a.hi<b.lo=>I::exact(1),Lt if a.lo>=b.hi=>I::exact(0),Le if a.hi<=b.lo=>I::exact(1),Le if a.lo>b.hi=>I::exact(0),
        Gt=>binary(Lt,b,a),Ge=>binary(Le,b,a),Eq|Ne|Lt|Le|And|Or=>boolean(),_=>top(),
    }
}
// Widen only loop-carried definitions, not incoming invariant facts. A
// blanket widening of all slots at an inner loop loses an outer iterator's
// bounds and can invent wraparound on the outer loop's increment.
fn written_slots(body:&[SirStmt],fuel:&mut usize)->Result<Vec<usize>,&'static str> {
    let mut todo:Vec<_>=body.iter().collect();let mut out=Vec::new();
    while let Some(s)=todo.pop(){vb::charge_node(crate::span::Span::new(0,0)).map_err(|_| "range graph work budget exceeded")?;*fuel=fuel.checked_sub(1).ok_or("range graph work budget exceeded")?;match s {
        SirStmt::Let {slot,..}|SirStmt::Assign {slot,..}=>out.push(*slot),
        SirStmt::ForRange {iter_slot,body,..}=>{out.push(*iter_slot);todo.extend(body);},
        SirStmt::While {body,..}=>todo.extend(body),
        SirStmt::If {then_body,else_body,..}=>{todo.extend(then_body);todo.extend(else_body);},
        SirStmt::Switch {cases,default_body,..}=>{todo.extend(default_body);for (_,body) in cases{todo.extend(body);}},
        SirStmt::CfgGraph {blocks,..}=>for b in blocks{todo.extend(&b.stmts);},
        _=>{},
    }}out.sort_unstable();out.dedup();Ok(out)
}
#[derive(Clone)]
struct Env {values:Vec<I>}
#[derive(Clone,Copy)]
enum Op<'a>{Nop,Expr(&'a SirExpr),Bind(usize,&'a SirExpr),Store(usize,Option<&'a SirExpr>,Option<usize>,&'a SirExpr),Return(Option<&'a SirExpr>),Assume(&'a SirExpr,bool),RangeInit(usize,usize,&'a SirExpr,&'a SirExpr),RangeTest(usize,usize,bool),Step(usize),Tail(&'a [SirExpr]),Vector(usize),Switch(&'a SirExpr,&'a [i64])}
struct Node<'a>{op:Op<'a>,next:Vec<usize>,widen:Vec<usize>}
struct Builder<'a>{nodes:Vec<Node<'a>>,slots:usize,mask_words:usize,fuel:usize}
impl<'a> Builder<'a>{
    fn node(&mut self,op:Op<'a>,next:Vec<usize>)->Result<usize,&'static str>{vb::charge_node(crate::span::Span::new(0,0)).map_err(|_| "range graph node budget")?;if self.nodes.len()>=200_000{return Err("range graph node budget");}let n=self.nodes.len();self.nodes.push(Node {op,next,widen:Vec::new()});Ok(n)}
    fn set_widen(&mut self,node:usize,writes:Vec<usize>)->Result<(),&'static str> {
        self.mask_words=self.mask_words.checked_add(writes.len()).ok_or("range widening mask overflow")?;
        if self.mask_words>1_000_000{return Err("range widening mask budget exceeded");}
        self.nodes[node].widen=writes;Ok(())
    }
    fn body(&mut self,body:&'a [SirStmt],mut next:usize,loops:Option<(usize,usize)>,depth:usize)->Result<usize,&'static str>{
        if depth>256{return Err("range graph depth budget");}
        for s in body.iter().rev(){next=match s {
            SirStmt::Let {slot,init}|SirStmt::Assign {slot,val:init}=>self.node(Op::Bind(*slot,init),vec![next])?,
            SirStmt::Expr(e)|SirStmt::Prefetch {idx:e,..}=>self.node(Op::Expr(e),vec![next])?,
            SirStmt::IndexAssign {base_slot,idx,val}=>self.node(Op::Store(*base_slot,Some(idx),None,val),vec![next])?,
            SirStmt::FieldAssign {base_slot,offset_slots,val}=>self.node(Op::Store(*base_slot,None,Some(*offset_slots),val),vec![next])?,
            SirStmt::Return(e)=>self.node(Op::Return(e.as_ref()),vec![])?,
            SirStmt::If {cond,then_body,else_body}=>{
                let a=self.body(then_body,next,loops,depth+1)?;let a=self.node(Op::Assume(cond,true),vec![a])?;
                let b=self.body(else_body,next,loops,depth+1)?;let b=self.node(Op::Assume(cond,false),vec![b])?;
                self.node(Op::Expr(cond),vec![a,b])?
            }
            SirStmt::While {cond,body}=>{
                let head=self.node(Op::Expr(cond),vec![])?;let writes=written_slots(body,&mut self.fuel)?;self.set_widen(head,writes)?;
                let run=self.body(body,head,Some((next,head)),depth+1)?;
                let a=self.node(Op::Assume(cond,true),vec![run])?;let b=self.node(Op::Assume(cond,false),vec![next])?;
                self.nodes[head].next=vec![a,b];head
            }
            SirStmt::ForRange {iter_slot,start,end,body,..}=>{
                let bound=self.slots;self.slots+=1;
                let head=self.node(Op::Nop,vec![])?;let mut writes=written_slots(body,&mut self.fuel)?;writes.push(*iter_slot);writes.sort_unstable();writes.dedup();self.set_widen(head,writes)?;let step=self.node(Op::Step(*iter_slot),vec![head])?;
                let run=self.body(body,step,Some((next,step)),depth+1)?;
                let a=self.node(Op::RangeTest(*iter_slot,bound,true),vec![run])?;let b=self.node(Op::RangeTest(*iter_slot,bound,false),vec![next])?;
                self.nodes[head].next=vec![a,b];self.node(Op::RangeInit(*iter_slot,bound,start,end),vec![head])?
            }
            SirStmt::Break|SirStmt::Continue=>{let (done,step)=loops.ok_or("range graph loop control")?;self.node(Op::Nop,vec![if matches!(s,SirStmt::Break){done}else{step}])?}
            SirStmt::Switch {scrut,cases,default_body}=>{
                let mut branches=vec![self.body(default_body,next,loops,depth+1)?];
                for (labels,body) in cases{let entry=self.body(body,next,loops,depth+1)?;branches.push(self.node(Op::Switch(scrut,labels),vec![entry])?);}
                self.node(Op::Expr(scrut),branches)?
            }
            SirStmt::CfgGraph {entry,blocks}=>{
                let mut writes=Vec::new();for b in blocks{writes.extend(written_slots(&b.stmts,&mut self.fuel)?);}writes.sort_unstable();writes.dedup();
                let mut labels=Vec::with_capacity(blocks.len());for _ in blocks{let n=self.node(Op::Nop,vec![])?;self.set_widen(n,writes.clone())?;labels.push(n);}
                for (i,b) in blocks.iter().enumerate(){let term=match &b.term{
                    SirCfgTerm::Jump(j)=>labels[*j],SirCfgTerm::ExitCfg=>next,
                    SirCfgTerm::Return(e)=>self.node(Op::Return(e.as_ref()),vec![])?,
                    SirCfgTerm::Branch {cond,then_bb,else_bb}=>{let a=self.node(Op::Assume(cond,true),vec![labels[*then_bb]])?;let b=self.node(Op::Assume(cond,false),vec![labels[*else_bb]])?;self.node(Op::Expr(cond),vec![a,b])?},
                };let start=self.body(&b.stmts,term,loops,depth+1)?;self.nodes[labels[i]].next=vec![start];}labels[*entry]
            }
            SirStmt::TailCallSelf {args}=>self.node(Op::Tail(args),vec![])?,
            SirStmt::SimdVecLoop {dst_slot,..}=>self.node(Op::Vector(*dst_slot),vec![next])?,
        }}Ok(next)
    }
}
struct EnumTags {segments:Vec<(i128,i128)>,hull:I}
impl EnumTags {
    fn new(def:&EnumDef)->Self {
        let mut tags:Vec<_>=def.variants.iter().map(|(_,n)|i128::from(*n)).collect();tags.sort_unstable();tags.dedup();
        let hull=tags.first().zip(tags.last()).map_or_else(top,|(&lo,&hi)|I::range(lo,hi));
        let mut segments:Vec<(i128,i128)>=Vec::new();for n in tags {if let Some(last)=segments.last_mut(){if last.1+1==n{last.1=n;continue;}}segments.push((n,n));}
        Self {segments,hull}
    }
    fn covers(&self,lo:i128,hi:i128)->bool {
        if lo>hi{return true;}
        let n=self.segments.partition_point(|(_,end)|*end<lo);
        self.segments.get(n).is_some_and(|(start,end)|*start<=lo&&*end>=hi)
    }
    fn accepts(&self,value:I)->bool {
        if value.is_non_zero()&&value.lo<=0&&value.hi>=0 {self.covers(value.lo,-1)&&self.covers(1,value.hi)}else{self.covers(value.lo,value.hi)}
    }
}
struct Checker<'a>{f:&'a SirFunc,funcs:&'a HashMap<&'a str,&'a SirFunc>,structs:&'a [StructDef],strings:&'a [String],enums:&'a HashMap<&'a str,EnumTags>,fuel:usize,scratch_words:usize}
impl Checker<'_>{
    fn error(&self,msg:impl Into<String>)->Diagnostic{Diagnostic::error("E0901",format!("independent ranges in `{}`: {}",self.f.name,msg.into()),self.f.span,"unproved integer/refinement obligation")}
    fn spend(&mut self,n:usize)->Result<(),Diagnostic>{vb::charge_work(n,self.f.span)?;self.fuel=self.fuel.checked_sub(n).ok_or_else(||self.error("range work budget exceeded"))?;Ok(())}
    fn with_env<R>(&mut self,env:&Env,f:impl FnOnce(&mut Self,&mut Env)->Result<R,Diagnostic>)->Result<R,Diagnostic> {
        self.spend(env.values.len())?;
        let words=self.scratch_words.checked_add(env.values.len()).ok_or_else(||self.error("range scratch overflow"))?;
        if words.checked_mul(std::mem::size_of::<I>()).map_or(true,|n|n>16*1024*1024){return Err(self.error("range scratch memory budget exceeded"));}
        self.scratch_words=words;let mut copy=env.clone();let result=f(self,&mut copy);self.scratch_words-=env.values.len();result
    }
    fn type_range(&self,ty:&Type)->I {
        if let Type::Enum(name)=ty {return self.enums[name.as_str()].hull;}
        declared(ty)
    }
    fn same_enum(&self,e:&SirExpr,name:&str)->bool {
        match e {
            SirExpr::Var(s)=>matches!(&self.f.locals[*s].ty,Type::Enum(n) if n==name),
            SirExpr::Call {func_name,..}=>matches!(&self.funcs[func_name.as_str()].ret_ty,Type::Enum(n) if n==name),
            SirExpr::StdCall {func:StdFn::BlackBox,args}=>self.same_enum(&args[0],name),
            SirExpr::Select {then_val,else_val,..}=>self.same_enum(then_val,name)&&self.same_enum(else_val,name),
            _=>false,
        }
    }
    fn expected_expr(&self,e:&SirExpr,value:I,ty:&Type)->Result<(),Diagnostic> {
        // A nominal tag invariant is inductive: parameters are constrained at
        // calls; every explicit write is checked below. No interval hull can
        // faithfully encode a sparse enum, so preserve nominal forwarding.
        if let Type::Enum(name)=ty {if self.same_enum(e,name){return Ok(());}}
        self.expected(value,ty)
    }
    fn expected(&self,value:I,ty:&Type)->Result<(),Diagnostic>{
        if let Type::Enum(name)=ty {
            if !self.enums[name.as_str()].accepts(value){return Err(self.error("unproved enum discriminant (gap or tag outside set)"));}
        } else if matches!(ty,Type::Int(_)|Type::BitInt {..}|Type::Bool) {
            let want=self.type_range(ty);if !subset(value,want){return Err(self.error(format!("value {} does not establish declared refinement {}",value.display(),want.display())));}
        }
        Ok(())
    }
    fn index(&self,slot:usize,iv:I)->Result<(),Diagnostic>{let Type::Array(_,n)=self.f.locals[slot].ty else{return Err(self.error("unresolved indexed object"));};if iv.lo<0||iv.hi>=n as i128{return Err(self.error(format!("array index {} is not proved within 0..{n}",iv.display())));}Ok(())}
    fn expr(&mut self,e:&SirExpr,env:&Env,check:bool,depth:usize)->Result<I,Diagnostic>{
        vb::charge_nodes(1,self.f.span)?;
        self.spend(1)?;if depth>256{return Err(self.error("range expression depth budget"));}
        use SirExpr::*;
        Ok(match e{
            Int(n)=>I::exact(*n),Bool(b)=>I::exact(i64::from(*b)),Var(s)=>env.values[*s],
            Binary {op,lhs,rhs,lhs_iv,rhs_iv}=>{
                let a=self.expr(lhs,env,check,depth+1)?;
                if matches!(op,BinOp::And|BinOp::Or) {
                    return self.with_env(env,|this,narrowed|{
                        if !this.assume(lhs,matches!(op,BinOp::And),narrowed)?{return Ok(I::exact(i64::from(matches!(op,BinOp::Or))));}
                        let b=this.expr(rhs,narrowed,check,depth+1)?;Ok(binary(*op,a,b))
                    });
                }
                let b=self.expr(rhs,env,check,depth+1)?;
                if check {
                    if matches!(op,BinOp::Div|BinOp::Rem)&&lhs_iv.lo>=0&&a.lo<0{return Err(self.error("nonnegative dividend annotation is not established"));}
                    if matches!(op,BinOp::Div|BinOp::Rem){self.division(a,b)?;if rhs_iv.lo>=2&&b.lo<2{return Err(self.error("positive divider annotation is not established"));}}
                }
                binary(*op,a,b)
            }
            Unary {op,expr}=>{let a=self.expr(expr,env,check,depth+1)?;match op{UnaryOp::Neg=>binary(BinOp::Sub,I::exact(0),a),UnaryOp::Not=>boolean(),UnaryOp::BitNot=>if let Some(a)=a.as_const(){I::exact(!a)}else{I::range(!a.hi,!a.lo)}}},
            Select {cond,then_val,else_val}=>{
                self.expr(cond,env,check,depth+1)?;
                let a=self.with_env(env,|this,inner|if this.assume(cond,true,inner)?{Ok(Some(this.expr(then_val,inner,check,depth+1)?))}else{Ok(None)})?;
                let b=self.with_env(env,|this,inner|if this.assume(cond,false,inner)?{Ok(Some(this.expr(else_val,inner,check,depth+1)?))}else{Ok(None)})?;
                match(a,b){(Some(a),Some(b))=>a.join(b),(Some(a),None)|(None,Some(a))=>a,_=>top()}
            }
            Index {base_slot,idx,..}=>{let i=self.expr(idx,env,check,depth+1)?;if check{self.index(*base_slot,i)?;}top()},
            SafeGetOr {idx,fallback,..}=>{self.expr(idx,env,check,depth+1)?;self.expr(fallback,env,check,depth+1)?;top()},
            FieldLoad {base_slot,offset_slots}=>{let Type::Struct(name)=&self.f.locals[*base_slot].ty else{unreachable!()};{let _=&self.structs.iter().find(|s|&s.name==name).unwrap().fields[*offset_slots];top()}},
            FloatBin {op,lhs,rhs,..}=>{self.expr(lhs,env,check,depth+1)?;self.expr(rhs,env,check,depth+1)?;if matches!(op,BinOp::Eq|BinOp::Ne|BinOp::Lt|BinOp::Le|BinOp::Gt|BinOp::Ge){boolean()}else{top()}},
            FloatBits(_)|StrId(_)=>top(),
            Call {func_name,args}=>{let callee=self.funcs[func_name.as_str()];for (e,(_,ty,_)) in args.iter().zip(&callee.params){let a=self.expr(e,env,check,depth+1)?;if check{self.expected_expr(e,a,ty)?;}}self.type_range(&callee.ret_ty)},
            StdCall {func,args}=>{
                let mut a=Vec::with_capacity(args.len());for e in args{a.push(self.expr(e,env,check,depth+1)?);}
                match func {
                    StdFn::BlackBox=>a[0],
                    StdFn::BitGet|StdFn::Parity|StdFn::IsPowerOfTwo|StdFn::IsPrime=>boolean(),
                    StdFn::UnpackLo|StdFn::UnpackHi=>I::range(0,u32::MAX as i128),
                    StdFn::MmioRead=>if let (Some(bytes),Some(signed))=(a[2].as_const(),a[3].as_const()){if matches!(bytes,1|2|4){declared(&Type::BitInt {signed:signed!=0,bits:(bytes*8) as u8})}else{top()}}else{top()},StdFn::Min=>I::range(a[0].lo.min(a[1].lo),a[0].hi.min(a[1].hi)),StdFn::Max=>I::range(a[0].lo.max(a[1].lo),a[0].hi.max(a[1].hi)),
                    StdFn::Clamp=>if a[1].hi<=a[2].lo{I::range(a[1].lo,a[2].hi)}else{top()},
                    StdFn::Abs=>absolute(a[0]),
                    StdFn::Popcnt|StdFn::Clz|StdFn::Ctz=>I::range(0,64),
                    StdFn::SliceLen|StdFn::FatPtrRawLen|StdFn::StrLen=>match &args[0]{StrId(i)=>I::exact(self.strings[*i].len() as i64),_=>I::range(0,i64::MAX as i128)},
                    StdFn::Len=>match &args[0]{Var(s)=>match self.f.locals[*s].ty{Type::Array(_,n)=>I::exact(n as i64),_=>I::range(0,i64::MAX as i128)},_=>I::range(0,i64::MAX as i128)},
                    StdFn::SliceGet {signed,bits,is_f32:false,..}=>declared(&Type::BitInt {signed:*signed,bits:*bits}),
                    StdFn::WrappingAdd=>binary(BinOp::Add,a[0],a[1]),StdFn::WrappingMul=>binary(BinOp::Mul,a[0],a[1]),
                    StdFn::DivOr=>a[0].div(a[1]).clamp_i64().join(a[2]),StdFn::ModOr=>a[0].rem(a[1]).clamp_i64().join(a[2]),
                    _=>match func.signature().result{crate::intrinsic_contracts::ResultKind::Bool=>boolean(),_=>top()},
                }
            }
            ArrayLit {slot,elems}=>{let Type::Array(ty,_)=&self.f.locals[*slot].ty else{unreachable!()};for e in elems{let a=self.expr(e,env,check,depth+1)?;if check{self.expected_expr(e,a,ty)?;}}top()},
            ArrayRepeat {slot,val,..}=>{let a=self.expr(val,env,check,depth+1)?;let Type::Array(ty,_)=&self.f.locals[*slot].ty else{unreachable!()};if check{self.expected_expr(e,a,ty)?;}top()},
            StructLit {slot,fields}=>{let Type::Struct(name)=&self.f.locals[*slot].ty else{unreachable!()};let definition=self.structs.iter().find(|s|&s.name==name).unwrap();for (e,(_,ty)) in fields.iter().zip(&definition.fields){let a=self.expr(e,env,check,depth+1)?;if check{self.expected_expr(e,a,ty)?;}}top()},
            Abs(e)=>{let a=self.expr(e,env,check,depth+1)?;absolute(a)},
            Popcnt(e)|Tzcnt(e)|Lzcnt(e)=>{self.expr(e,env,check,depth+1)?;I::range(0,64)},
            Min(a,b)|Max(a,b)=>{let a=self.expr(a,env,check,depth+1)?;let b=self.expr(b,env,check,depth+1)?;if matches!(e,Min(..)){I::range(a.lo.min(b.lo),a.hi.min(b.hi))}else{I::range(a.lo.max(b.lo),a.hi.max(b.hi))}},
            Clamp(a,b,c)=>{self.expr(a,env,check,depth+1)?;let b=self.expr(b,env,check,depth+1)?;let c=self.expr(c,env,check,depth+1)?;if b.hi<=c.lo{I::range(b.lo,c.hi)}else{top()}},
            Lea {base,index,scale,disp}=>{let a=if let Some(base)=base{self.expr(base,env,check,depth+1)?}else{I::exact(0)};let b=self.expr(index,env,check,depth+1)?;binary(BinOp::Add,binary(BinOp::Add,a,binary(BinOp::Mul,b,I::exact(i64::from(*scale)))),I::exact(i64::from(*disp)))},
            RuntimeDivMagic {dividend,divisor,..}=>{let a=self.expr(dividend,env,check,depth+1)?;let b=self.expr(divisor,env,check,depth+1)?;if check{self.division(a,b)?;if a.lo<0||b.lo<2{return Err(self.error("runtime unsigned divider lacks nonnegative dividend / divisor >= 2 proof"));}}binary(BinOp::Div,a,b)},
            ParReduce {iter_slot,start,end,init,body_expr,..}=>{let start=self.expr(start,env,check,depth+1)?;let end=self.expr(end,env,check,depth+1)?;self.expr(init,env,check,depth+1)?;if start.lo<end.hi{self.with_env(env,|this,inner|{inner.values[*iter_slot]=I::range(start.lo,end.hi-1);this.expr(body_expr,inner,check,depth+1)})?;}top()},
            _=>{for e in crate::sir_verify::expr_children(e){self.expr(e,env,check,depth+1)?;}top()},
        })
    }
    fn division(&self,a:I,b:I)->Result<(),Diagnostic>{if !b.is_non_zero(){return Err(self.error("divisor is not independently proved nonzero"));}if a.lo<=i64::MIN as i128&&a.hi>=i64::MIN as i128&&b.lo<=-1&&b.hi>=-1{return Err(self.error("signed division overflow is not excluded"));}Ok(())}
    fn relation(&mut self,l:&SirExpr,r:&SirExpr,op:BinOp,env:&mut Env)->Result<bool,Diagnostic>{
        let a=self.expr(l,env,false,0)?;let b=self.expr(r,env,false,0)?;
        let mut av=a;let mut bv=b;
        use BinOp::*;match op{
            Eq=>{let Some(i)=meet(a,b)else{return Ok(false)};av=i;bv=i;},
            Ne=>{if a.as_const()==Some(0){bv.non_zero=true;}if b.as_const()==Some(0){av.non_zero=true;}if a.as_const().is_some()&&a.as_const()==b.as_const(){return Ok(false);}},
            Lt|Le=>{let delta=i128::from(op==Lt);av.hi=av.hi.min(b.hi-delta);bv.lo=bv.lo.max(a.lo+delta);},
            Gt=>return self.relation(r,l,Lt,env),Ge=>return self.relation(r,l,Le,env),_=>{},
        }
        if let Some(v)=meet(a,av){if let SirExpr::Var(s)=l{env.values[*s]=v;}}else{return Ok(false);}
        if let Some(v)=meet(b,bv){if let SirExpr::Var(s)=r{env.values[*s]=v;}}else{return Ok(false);}
        Ok(true)
    }
    fn assume(&mut self,e:&SirExpr,truth:bool,env:&mut Env)->Result<bool,Diagnostic>{
        vb::charge_nodes(1,self.f.span)?;
        self.spend(1)?;
        match e{
            SirExpr::Bool(b)=>Ok(*b==truth),SirExpr::Unary {op:UnaryOp::Not,expr}=>self.assume(expr,!truth,env),
            SirExpr::Binary {op:BinOp::And,lhs,rhs,..} if truth=>{if !self.assume(lhs,true,env)?{return Ok(false);}self.assume(rhs,true,env)},
            SirExpr::Binary {op:BinOp::Or,lhs,rhs,..} if !truth=>{if !self.assume(lhs,false,env)?{return Ok(false);}self.assume(rhs,false,env)},
            SirExpr::Binary {op,lhs,rhs,..} if matches!(op,BinOp::Eq|BinOp::Ne|BinOp::Lt|BinOp::Le|BinOp::Gt|BinOp::Ge)=>{
                let op=if truth{*op}else{match op{BinOp::Eq=>BinOp::Ne,BinOp::Ne=>BinOp::Eq,BinOp::Lt=>BinOp::Ge,BinOp::Le=>BinOp::Gt,BinOp::Gt=>BinOp::Le,_=>BinOp::Lt}};self.relation(lhs,rhs,op,env)
            }
            SirExpr::Var(s)=>{let Some(i)=meet(env.values[*s],I::exact(i64::from(truth)))else{return Ok(false)};env.values[*s]=i;Ok(true)},
            _=>Ok(true),
        }
    }
    fn transfer(&mut self,op:Op<'_>,env:&mut Env,check:bool)->Result<bool,Diagnostic>{
        vb::charge_work(1,self.f.span)?;
        match op{
            Op::Nop=>{},Op::Expr(e)=>{self.expr(e,env,check,0)?;if let SirExpr::StdCall {func:StdFn::Assert,args}=e{return self.assume(&args[0],true,env);}},
            Op::Bind(s,e)=>{let value=self.expr(e,env,check,0)?;if check{self.expected_expr(e,value,&self.f.locals[s].ty)?;}env.values[s]=value;},
            Op::Store(s,idx,field,e)=>{
                if let Some(idx)=idx{let a=self.expr(idx,env,check,0)?;if check{self.index(s,a)?;}}
                let a=self.expr(e,env,check,0)?;
                if check{let ty=if let Some(field)=field{let Type::Struct(name)=&self.f.locals[s].ty else{unreachable!()};self.structs.iter().find(|d|&d.name==name).unwrap().fields.get(field).map(|(_,ty)|ty)}else{if let Type::Array(t,_)=&self.f.locals[s].ty{Some(t.as_ref())}else{None}};if let Some(ty)=ty{self.expected_expr(e,a,ty)?;}}
            }
            Op::Return(e)=>{if let Some(e)=e{let a=self.expr(e,env,check,0)?;if check{self.expected_expr(e,a,&self.f.ret_ty)?;}}},
            Op::Assume(e,b)=>return self.assume(e,b,env),
            Op::RangeInit(s,b,start,end)=>{env.values[s]=self.expr(start,env,check,0)?;env.values[b]=self.expr(end,env,check,0)?;},
            Op::RangeTest(s,b,truth)=>{
                let left=SirExpr::Var(s);let right=SirExpr::Var(b);
                if !self.relation(&left,&right,if truth{BinOp::Lt}else{BinOp::Ge},env)?{return Ok(false);}
                if truth&&check{self.expected(env.values[s],&self.f.locals[s].ty)?;}
            },
            Op::Step(s)=>env.values[s]=binary(BinOp::Add,env.values[s],I::exact(1)),
            Op::Tail(args)=>{for (e,(_,ty,_)) in args.iter().zip(&self.f.params){let a=self.expr(e,env,check,0)?;if check{self.expected_expr(e,a,ty)?;}}},
            Op::Vector(s)=>env.values[s]=top(),
            Op::Switch(e,labels)=>{if let SirExpr::Var(s)=e{let mut fact=None;for &n in labels{if let Some(i)=meet(env.values[*s],I::exact(n)){fact=Some(fact.map_or(i,|a:I|a.join(i)));}}if let Some(i)=fact{env.values[*s]=i;}else{return Ok(false);}}},
        }Ok(true)
    }
}
#[derive(Default,Debug,Clone,Copy)]
pub(crate) struct Coverage {pub checked:usize,pub uncovered:usize}
fn scalar(ty:&Type)->bool {matches!(ty,Type::Int(_)|Type::BitInt {..}|Type::Bool|Type::Float(_)|Type::F32|Type::Enum(_)|Type::Void)}
// Unsupported memory shapes do NOT get a range proof receipt. Existing type,
// lifetime, initialization and region gates still apply to every function.
fn scalar_fragment<'a>(p:&'a CompiledProgram)->Result<HashSet<&'a str>,Diagnostic>{
    vb::charge_work(p.funcs.len(),crate::span::Span::new(0,0))?;
    let mut covered:HashSet<_>=p.funcs.iter().filter(|f|scalar(&f.ret_ty)&&f.locals.iter().all(|l|scalar(&l.ty))&&f.params.iter().all(|(_,ty,_)|scalar(ty))).map(|f|f.name.as_str()).collect();
    let mut callers:HashMap<&str,Vec<&str>>=HashMap::new();
    for f in &p.funcs {
        vb::charge_work(1,f.span)?;
        let mut statements:Vec<_>=f.body.iter().collect();let mut expressions=Vec::new();
        while let Some(s)=statements.pop(){vb::charge_node(f.span)?;
            match s {
                SirStmt::Let {init,..}|SirStmt::Assign {val:init,..}|SirStmt::Expr(init)|SirStmt::Return(Some(init))=>expressions.push(init),
                SirStmt::If {cond,then_body,else_body}=>{expressions.push(cond);statements.extend(then_body);statements.extend(else_body);},
                SirStmt::While {cond,body}=>{expressions.push(cond);statements.extend(body);},
                SirStmt::ForRange {iter_slot,start,end,body,..}=>{
                    if !matches!(f.locals[*iter_slot].ty,Type::Int(_)|Type::BitInt {..}) {covered.remove(f.name.as_str());}
                    expressions.extend([start,end]);statements.extend(body);
                },
                SirStmt::Switch {scrut,cases,default_body}=>{expressions.push(scrut);statements.extend(default_body);for (_,body) in cases{statements.extend(body);}},
                SirStmt::CfgGraph {blocks,..}=>for b in blocks {statements.extend(&b.stmts);match &b.term{SirCfgTerm::Branch {cond,..}=>expressions.push(cond),SirCfgTerm::Return(Some(e))=>expressions.push(e),_=>{}}},
                SirStmt::TailCallSelf {args}=>expressions.extend(args),
                SirStmt::Break|SirStmt::Continue|SirStmt::Return(None)=>{},
                _=>{covered.remove(f.name.as_str());},
            }
        }
        while let Some(e)=expressions.pop(){vb::charge_node(f.span)?;
            match e {
                SirExpr::Call {func_name,..}=>callers.entry(func_name).or_default().push(&f.name),
                // Embedded array/descriptor forms can occur without a local
                // of that type; exclude them explicitly as well.
                SirExpr::ParReduce {..}|SirExpr::ArrayLit {..}|SirExpr::ArrayRepeat {..}|SirExpr::StructLit {..}|SirExpr::Index {..}|SirExpr::SafeGetOr {..}|SirExpr::FieldLoad {..}=>{covered.remove(f.name.as_str());},
                SirExpr::StdCall {func:StdFn::SharedBorrow|StdFn::SharedRead {..}|StdFn::FatPtrMake|StdFn::FatPtrRawPtr|StdFn::FatPtrRawLen,..}=>{covered.remove(f.name.as_str());},
                _=>{},
            }
            expressions.extend(crate::sir_verify::expr_children(e));
        }
    }
    let mut queue:VecDeque<_>=p.funcs.iter().filter(|f|!covered.contains(f.name.as_str())).map(|f|f.name.as_str()).collect();
    while let Some(callee)=queue.pop_front(){vb::charge_work(1,crate::span::Span::new(0,0))?;if let Some(parents)=callers.get(callee){for &parent in parents{if covered.remove(parent){queue.push_back(parent);}}}}
    Ok(covered)
}
pub(crate) fn verify(p:&CompiledProgram,funcs:&HashMap<&str,&SirFunc>)->Result<Coverage,Diagnostic>{
    let covered=scalar_fragment(p)?;let mut fuel=20_000_000;
    vb::charge_work(p.enums.len(),crate::span::Span::new(0,0))?;
    let enums:HashMap<_,_>=p.enums.iter().map(|d|(d.name.as_str(),EnumTags::new(d))).collect();
    for f in &p.funcs{
        vb::charge_work(1,f.span)?;
        if !covered.contains(f.name.as_str()){continue;}
        let mut c=Checker {f,funcs,structs:&p.structs,strings:&p.strings,enums:&enums,fuel,scratch_words:0};
        let mut b=Builder {nodes:Vec::new(),slots:f.locals.len(),mask_words:0,fuel:2_000_000};
        let end=b.node(Op::Nop,vec![]).map_err(|e|c.error(e))?;let entry=b.body(&f.body,end,None,0).map_err(|e|c.error(e))?;
        let per_node=b.slots.checked_mul(std::mem::size_of::<I>()).and_then(|n|n.checked_add(std::mem::size_of::<Node<'_>>()+std::mem::size_of::<Option<Env>>()+4*std::mem::size_of::<usize>()));
        let masks=b.nodes.iter().try_fold(0usize,|n,node|node.widen.len().checked_mul(std::mem::size_of::<usize>()).and_then(|k|n.checked_add(k)));
        if per_node.and_then(|n|n.checked_mul(b.nodes.len()+2)).and_then(|n|masks.and_then(|k|n.checked_add(k))).map_or(true,|n|n>64*1024*1024){return Err(c.error("range state memory budget exceeded"));}
        let mut initial=Env {values:vec![top();b.slots]};for (_,ty,s) in &f.params{initial.values[*s]=c.type_range(ty);}
        let mut incoming:Vec<Option<Env>>=vec![None;b.nodes.len()];incoming[entry]=Some(initial);
        let mut changes=vec![0usize;b.nodes.len()];let mut queue=VecDeque::from([entry]);let mut queued=vec![false;b.nodes.len()];queued[entry]=true;
        while let Some(n)=queue.pop_front(){queued[n]=false;c.spend(b.slots.max(1))?;let mut out=incoming[n].as_ref().unwrap().clone();if !c.transfer(b.nodes[n].op,&mut out,false)?{continue;}
            for &next in &b.nodes[n].next{c.spend(b.slots.max(1))?;let changed=if let Some(old)=&mut incoming[next]{let mut changed=false;for (slot,(a,value)) in old.values.iter_mut().zip(&out.values).enumerate(){let mut i=a.join(*value);if changes[next]>=4&&b.nodes[next].widen.binary_search(&slot).is_ok(){if i.lo<a.lo{i.lo=i64::MIN as i128;}if i.hi>a.hi{i.hi=i64::MAX as i128;}}changed|=*a!=i;*a=i;}changed}else{incoming[next]=Some(out.clone());true};
                if changed{changes[next]+=1;if !queued[next]{queued[next]=true;queue.push_back(next);}}
            }
        }
        for (node,env) in b.nodes.iter().zip(incoming){if let Some(mut env)=env{c.transfer(node.op,&mut env,true)?;}}
        fuel=c.fuel;
    }Ok(Coverage {checked:covered.len(),uncovered:p.funcs.len()-covered.len()})
}

#[cfg(test)]
mod tests {
    use super::*;
    // This evaluator uses Rust machine operations, not Interval methods or
    // production simplifiers. Enumeration is a finite regression oracle, not
    // an assertion of universal equivalence.
    fn machine(op:BinOp,a:i64,b:i64)->Option<i64>{
        use BinOp::*;
        Some(match op {
            Add=>a.wrapping_add(b),Sub=>a.wrapping_sub(b),Mul=>a.wrapping_mul(b),
            Div=>a.checked_div(b)?,Rem=>a.checked_rem(b)?,SafeDiv=>a.checked_div(b).unwrap_or(0),
            BitAnd=>a&b,BitOr=>a|b,BitXor=>a^b,Shl=>a.wrapping_shl(b as u32),Shr=>a.wrapping_shr(b as u32),
            Eq=>i64::from(a==b),Ne=>i64::from(a!=b),Lt=>i64::from(a<b),Le=>i64::from(a<=b),Gt=>i64::from(a>b),Ge=>i64::from(a>=b),
            And=>i64::from(a!=0&&b!=0),Or=>i64::from(a!=0||b!=0),
        })
    }
    fn contains(i:I,n:i64)->bool{i.lo<=n as i128&&i.hi>=n as i128&&(!i.is_non_zero()||n!=0)}
    fn samples(i:I)->Vec<i64>{
        let mut out=vec![i.lo as i64,i.hi as i64];
        for n in [i64::MIN,i64::MIN+1,-65,-64,-63,-2,-1,0,1,2,3,4,5,31,32,63,64,65,i64::MAX-1,i64::MAX]{if contains(i,n){out.push(n);}}
        if i.hi-i.lo<=12 {for n in i.lo..=i.hi {if contains(i,n as i64){out.push(n as i64);}}}
        out.retain(|n|contains(i,*n));out.sort_unstable();out.dedup();out
    }
    #[test]
    fn independent_machine_samples_are_contained_in_every_binary_transfer(){
        use BinOp::*;
        let ops=[Add,Sub,Mul,Div,SafeDiv,Rem,BitAnd,BitOr,BitXor,Shl,Shr,Eq,Ne,Lt,Le,Gt,Ge,And,Or];
        let mut intervals=Vec::new();for lo in -4..=4 {for hi in lo..=4 {intervals.push(I::range(lo,hi));}}
        intervals.extend([top(),I::exact(i64::MIN),I::exact(i64::MAX),I::range(i64::MIN as i128,i64::MIN as i128+2),I::range(i64::MAX as i128-2,i64::MAX as i128),I::range(0,i64::MAX as i128),I::range(i64::MIN as i128,-1),I::range(-4,4).with_non_zero(true)]);
        let mut checks=0usize;
        for &a in &intervals {for &b in &intervals {for op in ops {
            let result=binary(op,a,b);
            for x in samples(a) {for y in samples(b) {if let Some(n)=machine(op,x,y){checks+=1;assert!(contains(result,n),"{op:?} {a:?} {b:?}: {x}, {y} => {n} not in {result:?}");}}}
        }}}
        assert!(checks>500_000,"insufficient independent finite coverage: {checks}");
    }
    #[test]
    fn interval_intersection_never_removes_a_common_concrete_value(){
        let intervals=[top(),I::range(-4,4),I::range(-4,4).with_non_zero(true),I::exact(0),I::exact(-1),I::exact(1)];
        for a in intervals {for b in intervals {for n in -5..=5 {let actual=meet(a,b).map_or(false,|i|contains(i,n));assert_eq!(actual,contains(a,n)&&contains(b,n));}}}
    }
}
