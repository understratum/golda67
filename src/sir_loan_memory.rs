//! May-payload memory, separate from definite initialized-byte masks. Keys are
//! physical objects and absolute words. CFG joins union payloads; exclusive
//! typed stores replace a word; ordinary/ambiguous stores are weak updates.
use crate::sir_memory_contracts::Argument;
#[derive(Clone,Default,PartialEq,Eq)]
pub(crate) struct Cell {pub summary:Argument,pub words:Vec<Argument>}
impl Cell {
    fn join(&mut self,b:&Self)->bool{
        let mut summary=self.summary.join(b.summary);
        // A differing shape cannot retain a predecessor's exact word table.
        // Fold every discarded lane into the may-summary before forgetting it.
        if self.words.len()!=b.words.len(){
            for word in self.words.iter().chain(&b.words){summary=summary.join(*word);}
            let changed=summary!=self.summary||!self.words.is_empty();
            self.summary=summary;self.words.clear();return changed;
        }
        let mut changed=summary!=self.summary;self.summary=summary;
        for (a,b) in self.words.iter_mut().zip(&b.words){let next=a.join(*b);changed|=next!=*a;*a=next;}
        changed
    }
}
#[derive(Clone,Default,PartialEq,Eq)]
pub(crate) struct Memory {pub cells:Vec<Cell>,pub dirty:Vec<bool>,pub stack:std::collections::BTreeMap<usize,Cell>,pub spare:u128,pub may_live:u128,pub renewed:u128}
// Freeing a may-alias chooses ONE runtime allocation. Only a singleton
// target establishes that an allocation is absent on every returning path.
pub(crate) fn after_free(may_live:u128,targets:u128)->u128{
    if targets.count_ones()==1{may_live&!targets}else{may_live}
}
impl Memory {
    pub fn bytes(&self)->usize{let cell=|c:&Cell|c.words.len().checked_mul(std::mem::size_of::<Argument>()).and_then(|n|n.checked_add(64)).unwrap_or(usize::MAX);self.cells.iter().map(cell).sum::<usize>().saturating_add(self.dirty.len()).saturating_add(self.stack.values().map(cell).sum::<usize>())}
    pub fn join(&mut self,b:&Self)->bool{
        let mut changed=false;let live=self.may_live|b.may_live;changed|=live!=self.may_live;self.may_live=live;let renewed=self.renewed|b.renewed;changed|=renewed!=self.renewed;self.renewed=renewed;
        for (a,b) in self.cells.iter_mut().zip(&b.cells){
            changed|=a.join(b);
        }
        // Backing present on only one predecessor is not definitely initialized.
        // Apply this symmetrically: queue/predecessor order is not evidence.
        for (&id,a) in &mut self.stack{if !b.stack.contains_key(&id){changed|=!a.summary.invalid;a.summary.invalid=true;for word in &mut a.words{changed|=!word.invalid;word.invalid=true;}}}
        for (&id,b) in &b.stack{
            if let Some(a)=self.stack.get_mut(&id){changed|=a.join(b);}
            else{let mut value=b.clone();value.summary.invalid=true;for a in &mut value.words{a.invalid=true;}self.stack.insert(id,value);changed=true;}
        }
        for(a,b)in self.dirty.iter_mut().zip(&b.dirty){changed|=*b&&!*a;*a|=*b;}changed
    }
    pub fn load(&self,mut objects:u128,offset:Option<u64>,width:Option<u64>)->Argument{
        let index=offset.filter(|n|n%8==0).filter(|_|width==Some(8)).and_then(|n|usize::try_from(n/8).ok());
        let mut result=None;
        while objects!=0{let i=objects.trailing_zeros() as usize;objects&=objects-1;
            let value=self.cells.get(i).map(|c|index.and_then(|i|c.words.get(i)).copied().unwrap_or(c.summary)).unwrap_or(Argument {unproved:true,..Argument::default()});
            result=Some(result.map_or(value,|a:Argument|a.join(value)));
        }
        let mut a=result.unwrap_or_default();if index.is_none(){a.descriptor=None;a.number=None;a.length_token=None;a.unproved=true;}a
    }
    pub fn store(&mut self,objects:u128,offset:Option<u64>,width:Option<u64>,value:Argument,strong:bool){
        let index=offset.filter(|n|n%8==0).filter(|_|width==Some(8)).and_then(|n|usize::try_from(n/8).ok());
        let exact=objects.count_ones()==1;let mut targets=objects;
        while targets!=0{let i=targets.trailing_zeros() as usize;targets&=targets-1;let Some(c)=self.cells.get_mut(i)else{continue;};self.dirty[i]=true;
            if let Some(word)=index.and_then(|i|c.words.get_mut(i)){
                *word=if exact&&strong{value}else{word.join(value)};
                c.summary=c.words.iter().copied().reduce(Argument::join).unwrap_or_default();
            }else{
                c.summary=c.summary.join(value);for word in &mut c.words{*word=word.join(value);}
            }
        }
    }
    pub fn retire(&mut self,objects:u128){
        for c in self.stack.values_mut(){for a in std::iter::once(&mut c.summary).chain(&mut c.words){if (a.objects|a.length_objects)&objects!=0||a.descriptor.is_some_and(|d|d.object&objects!=0){a.invalid=true;}}}
        for (i,c) in self.cells.iter_mut().enumerate(){for value in std::iter::once(&mut c.summary).chain(&mut c.words){if (value.objects|value.length_objects)&objects!=0||value.descriptor.is_some_and(|d|d.object&objects!=0){value.invalid=true;self.dirty[i]=true;}}}
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn freeing_a_may_alias_preserves_other_possible_live_allocations(){
        for live in 0u128..16{for targets in 1u128..16{
            if targets&!live!=0{continue;}
            let mut concrete_union=0;
            for selected in 0..4{if targets&(1<<selected)!=0{concrete_union|=live&!(1<<selected);}}
            assert_eq!(after_free(live,targets),concrete_union);
        }}
        assert_eq!(after_free(15,0),15);
    }
    #[test]
    fn field_payload_transfers_match_an_independent_boolean_machine(){
        // 6^4 schedules x two alias layouts x strong/weak = 5184 cases.
        for seed in 0..1296{for alias in [false,true]{for strong in [false,true]{
            let mut m=Memory {cells:vec![Cell {summary:Argument::default(),words:vec![Argument::default();2]};3],dirty:vec![false;3],..Memory::default()};
            let mut reference=[[false;2];2];let mut code=seed;
            for step in 0..4{let op=code%6;code/=6;let dst=if alias{0}else{step%2};let other=if alias{0}else{1-dst};let object=1u128<<(dst+1);
                let (index,borrowed)=match op{0=>(Some(0),false),1=>(Some(0),true),2=>(Some(1),reference[other][0]),3=>(Some(1),true),4=>(Some(1),false),_=>(None,true)};
                let value=if op==2{m.load(1u128<<(other+1),Some(0),Some(8))}else{Argument {loans:u128::from(borrowed),..Argument::default()}};
                m.store(object,index.map(|i|i*8),Some(8),value,strong);
                if let Some(index)=index{if strong{reference[dst][index as usize]=borrowed}else{reference[dst][index as usize]|=borrowed}}
                else{for a in &mut reference[dst]{*a|=borrowed}}
                for cell in 0..2{for word in 0..2{assert_eq!(m.load(1u128<<(cell+1),Some(word as u64*8),Some(8)).loans!=0,reference[cell][word],"seed={seed} alias={alias} strong={strong} step={step}");}}
            }
        }}}
    }
    #[test]
    fn payload_joins_are_may_unions_and_retirement_is_sticky(){
        let value=Argument {objects:8,loans:1,..Argument::default()};
        let mut a=Memory {cells:vec![Cell {summary:value,words:vec![value,Argument::default()]}],dirty:vec![false],..Memory::default()};let before=a.clone();a.retire(8);assert!(a.cells[0].words[0].invalid);assert!(!a.cells[0].words[1].invalid);a.join(&before);assert!(a.cells[0].words[0].invalid);
    }
    #[test]
    fn differing_backing_shapes_forget_exact_lanes_symmetrically(){
        fn state(n:usize,loan:u128)->Memory{
            let word=Argument {loans:loan,number:Some(42),..Default::default()};
            let cell=Cell {summary:word,words:vec![word;n]};
            let mut m=Memory {cells:vec![cell.clone()],dirty:vec![false],..Default::default()};
            m.stack.insert(7,cell);m
        }
        for a_len in 0..5{for b_len in 0..5{for c_len in 0..5{
            let a=state(a_len,1);let b=state(b_len,2);let c=state(c_len,4);
            let mut ab=a.clone();ab.join(&b);let mut ba=b.clone();ba.join(&a);
            assert!(ab==ba,"commutativity {a_len}/{b_len}");
            let mut left=ab.clone();left.join(&c);
            let mut bc=b.clone();bc.join(&c);let mut right=a.clone();right.join(&bc);
            assert!(left==right,"associativity {a_len}/{b_len}/{c_len}");
            let same=left.clone();assert!(!left.join(&same));assert!(left==same);
            for cell in [&left.cells[0],&left.stack[&7]]{
                assert_eq!(cell.summary.loans,7);
                if a_len!=b_len||b_len!=c_len{assert!(cell.words.is_empty());}
            }
        }}}
    }
    #[test]
    fn nominal_backing_joins_do_not_depend_on_predecessor_order(){
        let value=Argument {number:Some(42),..Default::default()};
        let mut present=Memory::default();present.stack.insert(3,Cell {summary:value,words:vec![value]});
        let absent=Memory::default();let mut left=present.clone();left.join(&absent);let mut right=absent;right.join(&present);
        assert!(left==right);assert!(left.stack[&3].words[0].invalid);
        assert!(!left.join(&right));
    }

}
