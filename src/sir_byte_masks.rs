//! Definite initialized bytes, keyed by resolved physical object identity.
//! View extent and initializedness are deliberately separate invariants.
use crate::{ast::*,sir_layout::Layouts,diag::Diagnostic};
#[derive(Clone,PartialEq,Eq)]
pub(crate) struct Facts {bits:Vec<u64>,complete:u128}
impl Facts {
    pub(crate) fn intersect(&mut self,b:&Self)->bool {
        let mut changed=false;for (x,y) in self.bits.iter_mut().zip(&b.bits){let n=*x&*y;changed|=n!=*x;*x=n;}
        let n=self.complete&b.complete;changed|=n!=self.complete;self.complete=n;changed
    }
    pub(crate) fn retire_objects(&mut self,objects:u128){self.complete&=!objects;}
    pub(crate) fn bytes(&self)->usize{self.bits.len()*8+16}
}
pub(crate) struct Layout {ranges:Vec<Option<(usize,usize)>>,words:usize}
fn mask(start:usize,end:usize)->u64{let lo=u64::MAX<<(start%64);let hi=if end%64==0{u64::MAX}else{(1u64<<(end%64))-1};lo&hi}
impl Layout {
    pub(crate) fn new(f:&SirFunc,places:&[u128],cells:usize,layouts:&Layouts<'_>)->Result<Self,Diagnostic>{
        let mut ranges=vec![None;cells];let mut bytes=0usize;
        for (slot,l) in f.locals.iter().enumerate(){if places[slot]!=0&&!l.ty.is_linear(){
            let n=if let Type::Sret(name)=&l.ty{Some(layouts.sret_bytes(name)?)}else if matches!(l.ty,Type::Array(..)){Some(layouts.bytes(&l.ty)?)}else{l.qword_count.checked_mul(8)}.ok_or_else(||Self::error(f,"byte layout overflow"))?;
            if bytes.checked_add(n).map_or(true,|n|n>1_000_000){return Err(Self::error(f,"initialized-byte fact budget exceeded"));}
            ranges[places[slot].trailing_zeros() as usize]=Some((bytes,n));bytes+=n;
        }}Ok(Self {ranges,words:bytes.div_ceil(64)})
    }
    pub(crate) fn error(f:&SirFunc,msg:&str)->Diagnostic{Diagnostic::error("E0901",format!("byte initialization in `{}`: {msg}",f.name),f.span,"unproved indirect initialized-byte/generation invariant")}
    pub(crate) fn words(&self)->usize{self.words}
    pub(crate) fn initial(&self)->Facts{Facts {bits:vec![0;self.words],complete:1}}
    pub(crate) fn initialized(&self,f:&Facts,mut objects:u128,offset:Option<u64>,count:Option<u64>)->bool {
        if count==Some(0){return true;}if objects==0{return false;}
        while objects!=0{let object=objects.trailing_zeros() as usize;objects&=objects-1;
            if f.complete&(1u128<<object)!=0{continue;}
            let Some((base,len))=self.ranges[object] else{return false;};
            let (start,count)=match (offset,count){(Some(start),Some(count))=>{
                let (Ok(start),Ok(count))=(usize::try_from(start),usize::try_from(count))else{return false;};
                if start.checked_add(count).map_or(true,|end|end>len){return false;}(start,count)
            },_ =>(0,len)};
            if count==0{continue;}
            let start=base+start;let end=start+count;
            for word in start/64..=(end-1)/64{let lo=start.max(word*64);let hi=end.min(word*64+64);let m=mask(lo,hi);if f.bits[word]&m!=m{return false;}}
        }true
    }
    /// A may-alias store cannot initialize every possible target. Exact
    /// singleton stores establish only the bytes physically written.
    pub(crate) fn write(&self,f:&mut Facts,objects:u128,offset:Option<u64>,count:Option<u64>){
        if objects.count_ones()!=1{return;}
        let object=objects.trailing_zeros() as usize;
        let Some((base,len))=self.ranges[object]else{return;};
        let (Some(start),Some(count))=(offset,count)else{return;};
        let (Ok(start),Ok(count))=(usize::try_from(start),usize::try_from(count))else{return;};
        if start.checked_add(count).map_or(true,|end|end>len)||count==0{return;}
        let start=base+start;let end=start+count;
        for word in start/64..=(end-1)/64{let lo=start.max(word*64);let hi=end.min(word*64+64);f.bits[word]|=mask(lo,hi);}
    }
    pub(crate) fn define(&self,f:&mut Facts,objects:u128){
        if objects.count_ones()!=1{return;}
        let object=objects.trailing_zeros() as usize;
        if let Some((_,len))=self.ranges[object]{self.write(f,objects,Some(0),Some(len as u64));}else{f.complete|=objects;}
    }
    pub(crate) fn retire(&self,f:&mut Facts,objects:u128){f.complete&=!objects;}
    /// Replace selected physical-object facts with a checked returning effect.
    /// Objects outside the relation (notably alpha-renamed SRET backing) stay put.
    pub(crate) fn apply(&self,target:&mut Facts,source:&Facts,objects:u128){
        target.complete=(target.complete&!objects)|(source.complete&objects);
        for (object,range) in self.ranges.iter().enumerate(){if objects&(1u128<<object)!=0{if let Some((base,len))=range{if *len!=0{let end=base+len;for word in base/64..=(end-1)/64{let lo=(*base).max(word*64);let hi=end.min(word*64+64);let m=mask(lo,hi);target.bits[word]=(target.bits[word]&!m)|(source.bits[word]&m);}}}}}
    }
    pub(crate) fn project(&self,f:&Facts,keep:u128)->Facts{
        let mut f=f.clone();f.complete&=keep;
        for (object,range) in self.ranges.iter().enumerate(){if keep&(1u128<<object)==0{if let Some((base,len))=range{if *len!=0{let end=base+len;for word in base/64..=(end-1)/64{let lo=(*base).max(word*64);let hi=end.min(word*64+64);f.bits[word]&=!mask(lo,hi);}}}}}f
    }
    pub(crate) fn extent(&self,objects:u128)->Option<u64>{
        if objects.count_ones()!=1{return None;}self.ranges[objects.trailing_zeros() as usize].map(|(_,n)|n as u64)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn byte_mask_operations_match_independent_boolean_model(){
        for len in [0,1,3,7,8,9,63,64,65,129]{
            let layout=Layout {ranges:vec![None,Some((0,len)),Some((len,len))],words:(len*2).div_ceil(64)};
            for seed in 0usize..80 {
                let mut facts=layout.initial();let mut model=vec![false;len];
                for step in 0usize..12 {
                    let start=(seed*17+step*13)%(len+3);let count=(seed+step*7)%17;
                    layout.write(&mut facts,2,Some(start as u64),Some(count as u64));
                    if start+count<=len{for x in &mut model[start..start+count]{*x=true;}}
                    for i in 0..len {assert_eq!(layout.initialized(&facts,2,Some(i as u64),Some(1)),model[i]);}
                    assert!(!layout.initialized(&facts,4,Some(0),Some(len as u64))||len==0);
                }
                let mut empty=layout.initial();empty.intersect(&facts);assert_eq!(layout.initialized(&empty,2,Some(0),Some(len as u64)),len==0);
            }
        }
    }
    #[test]
    fn ambiguous_aliases_and_unknown_offsets_cannot_create_definite_bytes(){
        let layout=Layout {ranges:vec![None,Some((0,8)),Some((8,8))],words:1};let mut facts=layout.initial();
        layout.write(&mut facts,6,Some(0),Some(8));layout.write(&mut facts,2,None,Some(8));
        assert!(!layout.initialized(&facts,2,Some(0),Some(1)));
        layout.define(&mut facts,2);assert!(!layout.initialized(&facts,6,Some(0),Some(8)));
        layout.define(&mut facts,4);assert!(layout.initialized(&facts,6,Some(0),Some(8)));
    }
    #[test]
    fn selected_fact_replacement_matches_independent_object_bytes(){
        for len in [0,1,3,7,8,9,63,64,65,129]{for keep in 0u128..8{for seed in 0..8{
            let layout=Layout {ranges:vec![None,Some((0,len)),Some((len,len))],words:(len*2).div_ceil(64)};
            let mut target=layout.initial();let mut source=layout.initial();
            for i in 0..len{for obj in 1..3{if (i+obj+seed)%3==0{layout.write(&mut target,1<<obj,Some(i as u64),Some(1));}if (i+obj*2+seed)%5==0{layout.write(&mut source,1<<obj,Some(i as u64),Some(1));}}}
            let before=target.clone();layout.apply(&mut target,&source,keep);
            for i in 0..len{for obj in 1..3{let reference=if keep&(1<<obj)!=0{&source}else{&before};assert_eq!(layout.initialized(&target,1<<obj,Some(i as u64),Some(1)),layout.initialized(reference,1<<obj,Some(i as u64),Some(1)));}}
            let projected=layout.project(&source,keep);for i in 0..len{for obj in 1..3{assert_eq!(layout.initialized(&projected,1<<obj,Some(i as u64),Some(1)),keep&(1<<obj)!=0&&layout.initialized(&source,1<<obj,Some(i as u64),Some(1)));}}
        }}}
    }

}
