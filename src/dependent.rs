//! Bounded, explicitly typed dependent core. No axioms, general recursion,
//! Type:Type, proof-by-timeout, or trust in machine integer annotations.
//! Terms are immutable, owner-scoped DAG handles, not raw arena indices.
use std::sync::atomic::{AtomicU64,Ordering};
static NEXT:AtomicU64=AtomicU64::new(1);
// Unique identity allocation without unstable atomic APIs. Overflow leaves
// the counter unchanged and cannot publish a duplicate owner identity.
fn allocate_identity(counter:&AtomicU64)->Option<u64>{
    let mut current=counter.load(Ordering::Relaxed);
    loop {
        let next=current.checked_add(1)?;
        match counter.compare_exchange_weak(current,next,Ordering::Relaxed,Ordering::Relaxed) {
            Ok(_)=>return Some(current),
            Err(observed)=>current=observed,
        }
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Hash)]
pub struct Id { owner:u64, index:usize }
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Term {
    Universe(u32), Var(u32), Nat, Zero, Succ(Id),
    Pi(Id,Id), Lam(Id,Id), App(Id,Id),
    Sigma(Id,Id), Pair { sigma:Id, first:Id, second:Id }, Fst(Id), Snd(Id),
    Eq { ty:Id, lhs:Id, rhs:Id }, Refl { ty:Id, value:Id },
    Transport { family:Id, equality:Id, value:Id },
    NatElim { motive:Id, zero:Id, step:Id, scrut:Id },
}
impl Term {
    fn children(self)->[Option<Id>;4] {use Term::*;match self {
        Universe(_)|Var(_)|Nat|Zero=>[None;4],
        Succ(a)|Fst(a)|Snd(a)=>[Some(a),None,None,None],
        Pi(a,b)|Lam(a,b)|App(a,b)|Sigma(a,b)|Refl {ty:a,value:b}=>[Some(a),Some(b),None,None],
        Pair {sigma:a,first:b,second:c}|Eq {ty:a,lhs:b,rhs:c}|Transport {family:a,equality:b,value:c}=>[Some(a),Some(b),Some(c),None],
        NatElim {motive:a,zero:b,step:c,scrut:d}=>[Some(a),Some(b),Some(c),Some(d)],
    }}
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub enum Error { ForeignTerm, Nodes, Fuel, Depth, Universe, Unbound, ExpectedType, ExpectedPi, ExpectedSigma, ExpectedEquality, Mismatch }
pub type Result<T>=std::result::Result<T,Error>;
pub struct Kernel { owner:u64, nodes:Vec<Term>, depths:Vec<usize>, fuel:usize, max_nodes:usize }
impl Default for Kernel {fn default()->Self{Self::new(100_000,1_000_000)}}
impl Kernel {
    pub fn new(max_nodes:usize,fuel:usize)->Self {
        let owner=allocate_identity(&NEXT).expect("dependent kernel identity exhaustion");
        Self {owner,nodes:Vec::new(),depths:Vec::new(),fuel,max_nodes:max_nodes.min(100_000)}
    }
    fn tick(&mut self)->Result<()> {self.fuel=self.fuel.checked_sub(1).ok_or(Error::Fuel)?;Ok(())}
    pub fn remaining_fuel(&self)->usize{self.fuel}
    pub fn term(&self,id:Id)->Result<Term>{if id.owner!=self.owner{return Err(Error::ForeignTerm);}self.nodes.get(id.index).copied().ok_or(Error::ForeignTerm)}
    pub fn node(&mut self,t:Term)->Result<Id>{
        self.tick()?;if self.nodes.len()>=self.max_nodes{return Err(Error::Nodes);}
        if matches!(t,Term::Universe(n) if n>32){return Err(Error::Universe);}
        let mut depth=1;for c in t.children().into_iter().flatten(){self.term(c)?;depth=depth.max(self.depths[c.index]+1);}
        if depth>128{return Err(Error::Depth);}
        let id=Id {owner:self.owner,index:self.nodes.len()};self.nodes.push(t);self.depths.push(depth);Ok(id)
    }
    // Transform free variables with an explicit binder depth. IDs are acyclic;
    // each recursive visit spends fuel, including allocation/capture avoidance.
    fn map(&mut self,t:Id,depth:u32,f:&mut impl FnMut(&mut Self,u32,u32)->Result<Id>)->Result<Id>{
        self.tick()?;if depth>128{return Err(Error::Depth);}use Term::*;
        let out=match self.term(t)? {
            Var(i)=>return f(self,i,depth), Universe(_)|Nat|Zero=>return Ok(t),
            Succ(a)=>Succ(self.map(a,depth,f)?),
            Pi(a,b)=>Pi(self.map(a,depth,f)?,self.map(b,depth+1,f)?),
            Lam(a,b)=>Lam(self.map(a,depth,f)?,self.map(b,depth+1,f)?),
            Sigma(a,b)=>Sigma(self.map(a,depth,f)?,self.map(b,depth+1,f)?),
            App(a,b)=>App(self.map(a,depth,f)?,self.map(b,depth,f)?),
            Pair {sigma,first,second}=>Pair {sigma:self.map(sigma,depth,f)?,first:self.map(first,depth,f)?,second:self.map(second,depth,f)?},
            Fst(a)=>Fst(self.map(a,depth,f)?),Snd(a)=>Snd(self.map(a,depth,f)?),
            Eq {ty,lhs,rhs}=>Eq {ty:self.map(ty,depth,f)?,lhs:self.map(lhs,depth,f)?,rhs:self.map(rhs,depth,f)?},
            Refl {ty,value}=>Refl {ty:self.map(ty,depth,f)?,value:self.map(value,depth,f)?},
            Transport {family,equality,value}=>Transport {family:self.map(family,depth,f)?,equality:self.map(equality,depth,f)?,value:self.map(value,depth,f)?},
            NatElim {motive,zero,step,scrut}=>NatElim {motive:self.map(motive,depth,f)?,zero:self.map(zero,depth,f)?,step:self.map(step,depth,f)?,scrut:self.map(scrut,depth,f)?},
        };self.node(out)
    }
    fn shift(&mut self,t:Id,by:u32)->Result<Id>{
        if by==0{return Ok(t);}
        self.map(t,0,&mut |k,i,depth|k.node(Term::Var(if i>=depth{i.checked_add(by).ok_or(Error::Depth)?}else{i})))
    }
    fn subst(&mut self,body:Id,arg:Id)->Result<Id>{
        self.map(body,0,&mut |k,i,depth|{
            if i==depth{k.shift(arg,depth)}else{k.node(Term::Var(if i>depth{i-1}else{i}))}
        })
    }
    fn whnf_at(&mut self,t:Id,depth:usize)->Result<Id>{
        self.tick()?;if depth>128{return Err(Error::Depth);}use Term::*;
        match self.term(t)? {
            App(f,a)=>{let f=self.whnf_at(f,depth+1)?;if let Lam(_,body)=self.term(f)?{let b=self.subst(body,a)?;self.whnf_at(b,depth+1)}else{self.node(App(f,a))}},
            Fst(p)=>{let p=self.whnf_at(p,depth+1)?;if let Pair {first,..}=self.term(p)?{self.whnf_at(first,depth+1)}else{self.node(Fst(p))}},
            Snd(p)=>{let p=self.whnf_at(p,depth+1)?;if let Pair {second,..}=self.term(p)?{self.whnf_at(second,depth+1)}else{self.node(Snd(p))}},
            Transport {family,equality,value}=>{let equality=self.whnf_at(equality,depth+1)?;if matches!(self.term(equality)?,Refl {..}){self.whnf_at(value,depth+1)}else{self.node(Transport {family,equality,value})}},
            NatElim {motive,zero,step,scrut}=>{let scrut=self.whnf_at(scrut,depth+1)?;match self.term(scrut)? {
                Zero=>self.whnf_at(zero,depth+1),
                Succ(n)=>{let ih=self.node(NatElim {motive,zero,step,scrut:n})?;let f=self.node(App(step,n))?;let out=self.node(App(f,ih))?;self.whnf_at(out,depth+1)},
                _=>self.node(NatElim {motive,zero,step,scrut}),
            }},
            _=>Ok(t),
        }
    }
    fn whnf(&mut self,t:Id)->Result<Id>{self.whnf_at(t,0)}
    fn convert_at(&mut self,a:Id,b:Id,depth:usize)->Result<bool>{
        self.tick()?;if depth>128{return Err(Error::Depth);}
        let a=self.whnf(a)?;let b=self.whnf(b)?;if a==b{return Ok(true);}
        let a=self.term(a)?;let b=self.term(b)?;
        // Constructor discriminants and non-child payloads must agree too.
        if std::mem::discriminant(&a)!=std::mem::discriminant(&b){return Ok(false);}
        match (a,b) { (Term::Var(x),Term::Var(y)) if x!=y=>return Ok(false),(Term::Universe(x),Term::Universe(y)) if x!=y=>return Ok(false),_=>{} }
        for (a,b) in a.children().into_iter().flatten().zip(b.children().into_iter().flatten()) {if !self.convert_at(a,b,depth+1)?{return Ok(false);}}
        Ok(true)
    }
    fn equal(&mut self,a:Id,b:Id)->Result<()> {if self.convert_at(a,b,0)?{Ok(())}else{Err(Error::Mismatch)}}
    fn sort(&mut self,t:Id,ctx:&mut Vec<Id>)->Result<u32>{let ty=self.infer_in(t,ctx)?;let ty=self.whnf(ty)?;if let Term::Universe(n)=self.term(ty)?{Ok(n)}else{Err(Error::ExpectedType)}}
    fn check_in(&mut self,t:Id,ty:Id,ctx:&mut Vec<Id>)->Result<()> {let actual=self.infer_in(t,ctx)?;self.equal(actual,ty)}
    fn infer_in(&mut self,t:Id,ctx:&mut Vec<Id>)->Result<Id>{
        self.tick()?;if ctx.len()>128{return Err(Error::Depth);}use Term::*;
        match self.term(t)? {
            Universe(n)=>self.node(Universe(n.checked_add(1).ok_or(Error::Universe)?)),
            Var(i)=>{let index=ctx.len().checked_sub(i as usize+1).ok_or(Error::Unbound)?;self.shift(ctx[index],i+1)},
            Nat=>self.node(Universe(0)),Zero=>self.node(Nat),Succ(n)=>{let nat=self.node(Nat)?;self.check_in(n,nat,ctx)?;Ok(nat)},
            Pi(dom,body)|Sigma(dom,body)=>{
                let a=self.sort(dom,ctx)?;ctx.push(dom);let b=self.sort(body,ctx);ctx.pop();let b=b?;self.node(Universe(a.max(b)))
            }
            Lam(dom,body)=>{self.sort(dom,ctx)?;ctx.push(dom);let b=self.infer_in(body,ctx);ctx.pop();self.node(Pi(dom,b?))},
            App(f,a)=>{let ty=self.infer_in(f,ctx)?;let ty=self.whnf(ty)?;let Pi(dom,body)=self.term(ty)? else{return Err(Error::ExpectedPi);};self.check_in(a,dom,ctx)?;self.subst(body,a)},
            Pair {sigma,first,second}=>{self.sort(sigma,ctx)?;let s=self.whnf(sigma)?;let Sigma(dom,body)=self.term(s)? else{return Err(Error::ExpectedSigma);};self.check_in(first,dom,ctx)?;let ty=self.subst(body,first)?;self.check_in(second,ty,ctx)?;Ok(sigma)},
            Fst(p)|Snd(p)=>{let ty=self.infer_in(p,ctx)?;let ty=self.whnf(ty)?;let Sigma(dom,body)=self.term(ty)? else{return Err(Error::ExpectedSigma);};if matches!(self.term(t)?,Fst(_)){Ok(dom)}else{let first=self.node(Fst(p))?;self.subst(body,first)}},
            Eq {ty,lhs,rhs}=>{let u=self.sort(ty,ctx)?;self.check_in(lhs,ty,ctx)?;self.check_in(rhs,ty,ctx)?;self.node(Universe(u))},
            Refl {ty,value}=>{self.sort(ty,ctx)?;self.check_in(value,ty,ctx)?;self.node(Eq {ty,lhs:value,rhs:value})},
            Transport {family,equality,value}=>{
                let eq=self.infer_in(equality,ctx)?;let eq=self.whnf(eq)?;let Eq {ty,lhs,rhs}=self.term(eq)? else{return Err(Error::ExpectedEquality);};
                self.family(family,ty,ctx)?;
                let input=self.node(App(family,lhs))?;self.check_in(value,input,ctx)?;self.node(App(family,rhs))
            }
            NatElim {motive,zero,step,scrut}=>{
                let nat=self.node(Nat)?;self.check_in(scrut,nat,ctx)?;self.family(motive,nat,ctx)?;
                let z=self.node(Zero)?;let zty=self.node(App(motive,z))?;self.check_in(zero,zty,ctx)?;
                let m1=self.shift(motive,1)?;let v0=self.node(Var(0))?;let ih=self.node(App(m1,v0))?;
                let m2=self.shift(motive,2)?;let v1=self.node(Var(1))?;let succ=self.node(Succ(v1))?;let result=self.node(App(m2,succ))?;
                let inner=self.node(Pi(ih,result))?;let sty=self.node(Pi(nat,inner))?;self.check_in(step,sty,ctx)?;
                self.node(App(motive,scrut))
            }
        }
    }
    fn family(&mut self,f:Id,domain:Id,ctx:&mut Vec<Id>)->Result<()> {
        let ty=self.infer_in(f,ctx)?;let ty=self.whnf(ty)?;
        let Term::Pi(dom,body)=self.term(ty)? else{return Err(Error::ExpectedPi);};self.equal(dom,domain)?;
        let body=self.whnf(body)?;if !matches!(self.term(body)?,Term::Universe(_)){return Err(Error::ExpectedType);}Ok(())
    }
    /// Only closed well-typed terms are exported as checked declarations.
    /// The type itself is checked, even if the term syntactically equals it.
    pub fn check(&mut self,term:Id,ty:Id)->Result<Checked>{
        self.sort(ty,&mut Vec::new())?;self.check_in(term,ty,&mut Vec::new())?;Ok(Checked {term,ty})
    }
}
/// Owner-bound immutable proof receipt. Construction is private.
#[derive(Clone,Copy,Debug)]
pub struct Checked { term:Id, ty:Id }
impl Checked {pub fn term(self)->Id{self.term}pub fn ty(self)->Id{self.ty}}

#[cfg(test)]
mod identity_tests {
    use super::*;
    #[test]
    fn overflow_does_not_wrap_or_publish_an_identity() {
        let counter=AtomicU64::new(u64::MAX-1);
        assert_eq!(allocate_identity(&counter),Some(u64::MAX-1));
        assert_eq!(allocate_identity(&counter),None);
        assert_eq!(counter.load(Ordering::Relaxed),u64::MAX);
    }
    #[test]
    fn concurrent_identity_allocation_is_unique() {
        let counter=AtomicU64::new(1);
        let mut ids=std::thread::scope(|scope| {
            let mut handles=Vec::new();
            for _ in 0..8 {let counter=&counter;handles.push(scope.spawn(move || {
                (0..1000).map(|_|allocate_identity(counter).unwrap()).collect::<Vec<_>>()
            }));}
            handles.into_iter().flat_map(|h|h.join().unwrap()).collect::<Vec<_>>()
        });
        ids.sort_unstable();
        assert_eq!(ids,(1..=8000).collect::<Vec<_>>());
    }
}
