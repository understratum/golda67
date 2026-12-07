// Included by frontend.rs. The dependent namespace is deliberately separate
// from runtime values: a proof cannot smuggle an unchecked SIR range annotation.
impl SinglePassCompiler {
    fn dep_error(msg:impl Into<String>,span:Span)->Diagnostic {
        Diagnostic::error("E0910",msg,span,"dependent term was not certified")
            .with_fix("supply a closed, well-typed total term; use Pi/lam binders and explicit app(f, x)")
    }
    fn dep_node(&mut self,t:crate::dependent::Term,span:Span)->Result<crate::dependent::Id,Diagnostic>{
        self.dependent.node(t).map_err(|e|Self::dep_error(format!("dependent kernel: {e:?}"),span))
    }
    fn parse_dependent_declaration(&mut self)->Result<(),Diagnostic>{
        let start=self.lexer.next_token()?.span;
        let (name,span)=self.expect_ident("dependent declaration")?;
        if Self::dep_reserved(&name)||self.dependent_defs.contains_key(&name){return Err(Self::dep_error("duplicate or reserved dependent name",span));}
        self.expect(&TokenKind::Colon,"`:` before dependent type")?;
        let ty=self.parse_dependent_term(&mut Vec::new(),0)?;
        self.expect(&TokenKind::Eq,"`=` before dependent term")?;
        let term=self.parse_dependent_term(&mut Vec::new(),0)?;
        let checked=self.dependent.check(term,ty).map_err(|e|Self::dep_error(format!("dependent check failed: {e:?}"),start.merge(span)))?;
        self.eat_optional_semi()?;
        self.dependent_defs.insert(name,checked);Ok(())
    }
    fn dep_reserved(name:&str)->bool {
        matches!(name,"Nat"|"zero"|"succ"|"Pi"|"lam"|"Sigma"|"app"|"pair"|"fst"|"snd"|"Eq"|"refl"|"transport"|"ind")||name.strip_prefix('U').is_some_and(|s|!s.is_empty()&&s.bytes().all(|b|b.is_ascii_digit()))
    }
    fn parse_dependent_term(&mut self,names:&mut Vec<String>,depth:usize)->Result<crate::dependent::Id,Diagnostic>{
        use crate::dependent::Term as D;
        let token=self.lexer.next_token()?;let span=token.span;
        if depth>96{return Err(Self::dep_error("dependent parser depth limit",span));}
        let name=match token.kind {
            TokenKind::Int(n) if (0..=256).contains(&n)=>{let mut value=self.dep_node(D::Zero,span)?;for _ in 0..n{value=self.dep_node(D::Succ(value),span)?;}return Ok(value);},
            TokenKind::Ident(name)=>name,
            _=>return Err(Self::dep_error("expected dependent term",span)),
        };
        if matches!(name.as_str(),"Pi"|"lam"|"Sigma") {
            self.expect(&TokenKind::LBracket,"`[` before dependent binder")?;
            let (binder,bspan)=self.expect_ident("dependent binder")?;
            if Self::dep_reserved(&binder){return Err(Self::dep_error("reserved dependent binder",bspan));}
            self.expect(&TokenKind::Colon,"`:` in dependent binder")?;
            let domain=self.parse_dependent_term(names,depth+1)?;
            self.expect(&TokenKind::RBracket,"`]` after dependent binder")?;
            names.push(binder);let body=self.parse_dependent_term(names,depth+1);names.pop();let body=body?;
            return self.dep_node(match name.as_str(){"Pi"=>D::Pi(domain,body),"lam"=>D::Lam(domain,body),_=>D::Sigma(domain,body)},span);
        }
        let arity=match name.as_str(){"succ"|"fst"|"snd"=>1,"app"|"refl"=>2,"pair"|"Eq"|"transport"=>3,"ind"=>4,_=>0};
        if arity!=0 {
            self.expect(&TokenKind::LParen,"`(` before dependent constructor arguments")?;
            let mut args=Vec::new();for i in 0..arity{if i!=0{self.expect(&TokenKind::Comma,"`,` between dependent arguments")?;}args.push(self.parse_dependent_term(names,depth+1)?);}
            self.expect(&TokenKind::RParen,"`)` after dependent arguments")?;
            return self.dep_node(match name.as_str(){
                "succ"=>D::Succ(args[0]),"fst"=>D::Fst(args[0]),"snd"=>D::Snd(args[0]),"app"=>D::App(args[0],args[1]),
                "refl"=>D::Refl {ty:args[0],value:args[1]},"pair"=>D::Pair {sigma:args[0],first:args[1],second:args[2]},
                "Eq"=>D::Eq {ty:args[0],lhs:args[1],rhs:args[2]},"transport"=>D::Transport {family:args[0],equality:args[1],value:args[2]},
                "ind"=>D::NatElim {motive:args[0],zero:args[1],step:args[2],scrut:args[3]},_=>unreachable!(),
            },span);
        }
        if let Some(index)=names.iter().rev().position(|n|n==&name){return self.dep_node(D::Var(index as u32),span);}
        match name.as_str(){"Nat"=>return self.dep_node(D::Nat,span),"zero"=>return self.dep_node(D::Zero,span),_=>{}}
        if let Some(level)=name.strip_prefix('U').and_then(|s|s.parse::<u32>().ok()){return self.dep_node(D::Universe(level),span);}
        self.dependent_defs.get(&name).map(|c|c.term()).ok_or_else(||Self::dep_error(format!("unknown dependent name `{name}`"),span))
    }
}
