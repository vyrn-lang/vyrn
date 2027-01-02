// Written by vyrn_syntax::recognizer from compiler/vyrn-syntax/vyrn.syntax. Do
// not edit: the test the_recognizer_is_fresh fails when this file differs from a
// fresh run, and VYRN_PIN=write rewrites it.

//! The syntactic rules of `vyrn.syntax` as Rust: one method of [`Recognizer`] per
//! rule that a start rule reaches. A method returns `Ok(false)` with the cursor
//! unmoved when its rule does not match, and `Err` when the rule refuses.

use super::{Capture, Form, Recognizer, R};
use crate::lexer::Tok;
use crate::rules::rule;

/// A rule with a node in the event log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Expr,
    Lambda,
    NsStruct,
    Tagged,
    RefLet,
    Folded,
    Fallible,
    TypeArgs,
    TupleType,
}

/// A rule whose close the host reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hook {
    TName,
    CtorHole,
    TypeName,
    IHead,
    IBind,
    Recv,
    RCap,
    IMethod,
    OFn,
    OName,
    IProto,
    PName,
    MName,
    PMethod,
    StmtExpr,
    PlainStmt,
    AwaitTail,
    ForkTail,
    RefLet,
    CName,
    CLet,
    CFn,
    TypeDecl,
    SkimBody,
    TestBody,
    OwnBody,
    DeclName,
    ImportName,
    Module,
    Item,
    Export,
    GenFn,
    MutFn,
    Import,
    Source,
    FnDecl,
    Params,
    Param,
    Ret,
    Type,
    Field,
}

/// The grammar's context flags.
#[derive(Clone, Copy, Default)]
pub(super) struct Flags {
    pub(super) quote: bool,
    pub(super) exported: bool,
    pub(super) collect: bool,
    pub(super) nostruct: bool,
    pub(super) annotated: bool,
    pub(super) defaults: bool,
    pub(super) methods: bool,
    pub(super) scoped: bool,
    pub(super) named: bool,
    pub(super) place: bool,
}

impl Recognizer<'_> {
    /// The `expect` row for the token named `token`.
    pub(super) fn expected(&mut self, token: &str) -> R {
        let me = self;
        me.refuse((me.here().0, me.here().1), |me| rule!(Expected, pty = token, aty = me.found()))
    }

    /// The `string` token; the host parses each hole with `Expr`.
    fn string(&mut self, tagged: bool) -> R {
        self.string_token(
            tagged,
            |me| {
                if !me._expr()? {
                    me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?;
                }
                Ok(true)
            },
            |detail| rule!(InInterpolation, detail),
            |src| rule!(InterpolationTrailing, src),
        )
    }

    fn _ident(&mut self) -> R {
        let me = self;
        let hit = me.eat_if(matches!(me.peek(), Tok::Ident(_)));
        Ok(hit)
    }

    fn _field_name(&mut self) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                ((matches!(me.peek(), t if t.is_word()) && matches!(me.ahead(1), Tok::Colon))
                    && (me.field_name() || (me.committed(p0) && me.expected("\"_\"")?)))
                || { me.back(p0); false }
            })
            || me._ident()?;
        Ok(hit)
    }

    fn _member(&mut self) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                ((me.no_newline_at(0) && matches!(me.peek(), t if t.is_word()))
                    && (me.field_name() || (me.committed(p0) && me.expected("\"_\"")?)))
                || { me.back(p0); false }
            })
            || me._ident()?;
        Ok(hit)
    }

    fn _close(&mut self) -> R {
        let me = self;
        let hit = me.close_gt();
        Ok(hit)
    }

    pub(super) fn _module(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (({ let _ = ({
                let p0 = me.save();
                (me.look(|me| Ok(({
                    let p0 = me.save();
                    (({ loop { let p = me.cur; if !me.eat_if(matches!(me.peek(), Tok::Doc(_))) || me.cur == p { break; } } true })
                        && (me._module_head()? || (me.committed(p0) && me.expected("Export")?)))
                    || { me.back(p0); false }
                })))
                    && ({ loop { let p = me.cur; if !me.eat_if(matches!(me.peek(), Tok::Doc(_))) || me.cur == p { break; } } true })
                    && (me._module_to()? || (me.committed(p0) && me.expected("Export")?)))
                || { me.back(p0); false }
            }); true })
                && (me.many_recovering(
                    Group::Module,
                    |me| matches!(me.peek(), Tok::Eof),
                    |me| Ok(me._item()?),
                    |me| me.expected("\"\""),
                    Some(|me: &mut Self| Ok(me._item_start()?)),
                )? || (me.committed(p0) && me.expected("\"\"")?)))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::Module, open, start)?;
        }
        Ok(hit)
    }

    fn _module_head(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Export)
                && (me.word("module") || (me.committed(p0) && me.expected("\"module\"")?))
                && (me.word("to") || (me.committed(p0) && me.expected("\"to\"")?))
                && (me.eat_if(matches!(me.peek(), Tok::Str(_))) || (me.committed(p0) && me.expected("\"\\\"\"")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _module_to(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Export)
                && (me.word("module") || (me.committed(p0) && me.expected("\"module\"")?))
                && (me.word("to") || (me.committed(p0) && me.expected("\"to\"")?))
                && (me.eat_if(matches!(me.peek(), Tok::Str(_))) || (me.committed(p0) && me.expected("\"\\\"\"")?))
                && ({ loop { let p = me.cur; if !({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Comma) && matches!(me.ahead(1), Tok::Str(_)))
                    && (me.eat(&Tok::Comma) || (me.committed(p0) && me.expected("Comma")?))
                    && (me.eat_if(matches!(me.peek(), Tok::Str(_))) || (me.committed(p0) && me.expected("\"\\\"\"")?)))
                || { me.back(p0); false }
            }) || me.cur == p { break; } } true })
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _item_start(&mut self) -> R {
        let me = self;
        let hit = me.eat(&Tok::Fn)
            || me.eat(&Tok::Type)
            || me.eat(&Tok::Protocol)
            || me.eat(&Tok::Impl)
            || me.eat(&Tok::Import)
            || me.eat(&Tok::Export)
            || me.eat(&Tok::Let)
            || ({
                let p0 = me.save();
                (me.eat(&Tok::Mut)
                    && (me.eat(&Tok::Fn) || (me.committed(p0) && me.expected("Fn")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.word("extern")
                    && (me.eat(&Tok::Fn) || (me.committed(p0) && me.expected("Fn")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.word("extern")
                    && (me.eat_if(matches!(me.peek(), Tok::Str(_))) || (me.committed(p0) && me.expected("\"\\\"\"")?))
                    && ((
                    me.eat(&Tok::Fn)
                    || me.eat(&Tok::Type)
                ) || (me.committed(p0) && me.expected("Type")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.word("intrinsic")
                    && ((
                    me.eat(&Tok::Fn)
                    || me.eat(&Tok::Type)
                    || me.word("theorem")
                ) || (me.committed(p0) && me.expected("\"theorem\"")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.word("gen")
                    && (me.eat(&Tok::Fn) || (me.committed(p0) && me.expected("Fn")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.word("test")
                    && (me.eat_if(matches!(me.peek(), Tok::Str(_))) || (me.committed(p0) && me.expected("\"\\\"\"")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.word("bench")
                    && (me.eat_if(matches!(me.peek(), Tok::Str(_))) || (me.committed(p0) && me.expected("\"\\\"\"")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.word("theorem")
                    && (me.eat_if(matches!(me.peek(), Tok::Ident(_))) || (me.committed(p0) && me.expected("\"_\"")?)))
                || { me.back(p0); false }
            })
            || me._contract_head()?
            || me._setting_head()?
            || me.eat(&Tok::At);
        Ok(hit)
    }

    fn _contract_head(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.word("contract")
                && (me.eat_if(matches!(me.peek(), Tok::Ident(_))) || (me.committed(p0) && me.expected("\"_\"")?))
                && (me.eat(&Tok::LBrace) || (me.committed(p0) && me.expected("LBrace")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _setting_head(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.word("setting")
                && (me.eat_if(matches!(me.peek(), Tok::Ident(_))) || (me.committed(p0) && me.expected("\"_\"")?))
                && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    pub(super) fn _item(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (({ loop { let p = me.cur; if !me.eat_if(matches!(me.peek(), Tok::Doc(_))) || me.cur == p { break; } } true })
                && ((
                ({
                    let p0 = me.save();
                    (matches!(me.peek(), Tok::At)
                        && (me._annotated()? || (me.committed(p0) && me.expected("At")?)))
                    || { me.back(p0); false }
                })
                || matches!(me.peek(), Tok::Eof)
                || me._export()?
                || ({
                    let p0 = me.save();
                    (me.flags.quote
                        && (me.splice() || (me.committed(p0) && me.expected("\"\\0\"")?)))
                    || { me.back(p0); false }
                })
                || me._decl()?
            ) || (me.committed(p0) && me.expected("\"\"")?)))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::Item, open, start)?;
        }
        Ok(hit)
    }

    fn _annotated(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((me._annotation()? && ({ loop { let p = me.cur; if !me._annotation()? || me.cur == p { break; } } true }))
                && ((
                ({
                    let p0 = me.save();
                    (me.look(|me| Ok((
                        ({
                            let p0 = me.save();
                            (({ let _ = ({
                                let p0 = me.save();
                                (me.eat(&Tok::Export)
                                    && ({ let _ = me._export_to()?; true }))
                                || { me.back(p0); false }
                            }); true })
                                && ((
                                me.eat(&Tok::Type)
                                || me.eat(&Tok::Fn)
                                || ({
                                    let p0 = me.save();
                                    ((
                                        me.eat(&Tok::Mut)
                                        || me.word("gen")
                                    )
                                        && (me.eat(&Tok::Fn) || (me.committed(p0) && me.expected("Fn")?)))
                                    || { me.back(p0); false }
                                })
                            ) || (me.committed(p0) && me.expected("\"gen\"")?)))
                            || { me.back(p0); false }
                        })
                        || ({
                            let p0 = me.save();
                            (me.word("test")
                                && (me.eat_if(matches!(me.peek(), Tok::Str(_))) || (me.committed(p0) && me.expected("\"\\\"\"")?)))
                            || { me.back(p0); false }
                        })
                    )))
                        && ((
                        me._export()?
                        || me._decl()?
                    ) || (me.committed(p0) && me.expected("\"\"")?)))
                    || { me.back(p0); false }
                })
                || me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationTarget))?
            ) || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationTarget))?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _annotation(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::At)
                && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::Dot)
                    && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }); true })
                && ({ let _ = (
                me._values()?
                || me._struct_body()?
            ); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _export(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Export)
                && ((
                ({
                    let p0 = me.save();
                    (me.look(|me| Ok(({
                        let p0 = me.save();
                        (me._export_to()?
                            && (me.word("extern") || (me.committed(p0) && me.expected("\"extern\"")?))
                            && (me.eat(&Tok::Fn) || (me.committed(p0) && me.expected("Fn")?)))
                        || { me.back(p0); false }
                    })))
                        && (me._export_to()? || (me.committed(p0) && me.expected("\"to\"")?))
                        && (me.refuse((me.here().0, me.here().1), |me| rule!(ExportToExtern))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ExportToExtern))?)))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (({ let _ = me._export_to()?; true })
                        && (({ let old = std::mem::replace(&mut me.flags.exported, true); let hit = me._export_target()?; me.flags.exported = old; hit }) || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ExportNeedsDecl))?)))
                    || { me.back(p0); false }
                })
            ) || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ExportNeedsDecl))?)))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::Export, open, start)?;
        }
        Ok(hit)
    }

    fn _export_to(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "to") && matches!(me.ahead(1), Tok::Str(_)))
                && (me.word("to") || (me.committed(p0) && me.expected("\"to\"")?))
                && (me.eat_if(matches!(me.peek(), Tok::Str(_))) || (me.committed(p0) && me.expected("\"\\\"\"")?))
                && ({ loop { let p = me.cur; if !({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Comma) && matches!(me.ahead(1), Tok::Str(_)))
                    && (me.eat(&Tok::Comma) || (me.committed(p0) && me.expected("Comma")?))
                    && (me.eat_if(matches!(me.peek(), Tok::Str(_))) || (me.committed(p0) && me.expected("\"\\\"\"")?)))
                || { me.back(p0); false }
            }) || me.cur == p { break; } } true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _export_target(&mut self) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                (me.look(|me| Ok((
                    me.eat(&Tok::Fn)
                    || me.eat(&Tok::Type)
                    || me.eat(&Tok::Protocol)
                    || ({
                        let p0 = me.save();
                        (me.word("extern")
                            && (me.eat(&Tok::Fn) || (me.committed(p0) && me.expected("Fn")?)))
                        || { me.back(p0); false }
                    })
                    || ({
                        let p0 = me.save();
                        (me.word("intrinsic")
                            && ((
                            me.eat(&Tok::Fn)
                            || me.eat(&Tok::Type)
                            || me.word("theorem")
                        ) || (me.committed(p0) && me.expected("\"theorem\"")?)))
                        || { me.back(p0); false }
                    })
                    || ({
                        let p0 = me.save();
                        (me.word("gen")
                            && (me.eat(&Tok::Fn) || (me.committed(p0) && me.expected("Fn")?)))
                        || { me.back(p0); false }
                    })
                    || me._contract_head()?
                    || ({
                        let p0 = me.save();
                        (me.eat(&Tok::Mut)
                            && (me.eat(&Tok::Fn) || (me.committed(p0) && me.expected("Fn")?)))
                        || { me.back(p0); false }
                    })
                    || me.word("theorem")
                )))
                    && (me._decl()? || (me.committed(p0) && me.expected("\"\"")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Ident(w) if w == "extern") && matches!(me.ahead(1), Tok::Str(_)) && matches!(me.ahead(2), Tok::Type) && matches!(me.ahead(3), Tok::Ident(_)))
                    && (me._foreign()? || (me.committed(p0) && me.expected("\"extern\"")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.look(|me| Ok(me._setting_head()?))
                    && (me._setting()? || (me.committed(p0) && me.expected("\"setting\"")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Ident(w) if w == "module") && matches!(me.ahead(1), Tok::Ident(w) if w == "to") && matches!(me.ahead(2), Tok::Str(_)))
                    && (me.refuse((me.here().0, me.here().1), |me| rule!(ModuleToFirst))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ModuleToFirst))?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (matches!(me.peek(), Tok::Let)
                    && (me.refuse((me.here().0, me.here().1), |me| rule!(ModuleStateExport))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ModuleStateExport))?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (({ let from = me.cur; ({
                    let p0 = me.save();
                    (me.word("extern")
                        && (me.eat_if(matches!(me.peek(), Tok::Str(_))) || (me.committed(p0) && me.expected("\"\\\"\"")?)))
                    || { me.back(p0); false }
                }) && ({ let l_q = Capture { from, to: me.cur };
                    (me.refuse((me.line_of(l_q), me.col_of(l_q)), |me| rule!(ForeignExport))? || (me.committed(p0) && me.refuse((me.line_of(l_q), me.col_of(l_q)), |me| rule!(ForeignExport))?)) }) }))
                || { me.back(p0); false }
            })
            || me.refuse((me.here().0, me.here().1), |me| rule!(ExportNeedsDecl))?;
        Ok(hit)
    }

    fn _decl(&mut self) -> R {
        let me = self;
        let hit = me._import()?
            || me._prop_decl()?
            || me._type_decl()?
            || me._fn_decl()?
            || me._gen_fn()?
            || me._mut_fn()?
            || me._protocol()?
            || me._contract()?
            || me._impl()?
            || me._global()?
            || ({
                let p0 = me.save();
                (me.look(|me| Ok(me._setting_head()?))
                    && (me.refuse((me.here().0, me.here().1), |me| rule!(SettingNotExported))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(SettingNotExported))?)))
                || { me.back(p0); false }
            })
            || me._extern()?
            || me._foreign()?
            || me._intrinsic()?
            || me._intrinsic_type()?
            || me._axiom()?
            || me._test()?
            || me._bench()?
            || me._theorem()?
            || ({ me.skip((me.here().0, me.here().1), |me| rule!(TopLevelExpected, found = me.found())); true });
        Ok(hit)
    }

    fn _import(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (({ let from = me.cur; me.eat(&Tok::Import) && ({ let l_i = Capture { from, to: me.cur };
                ((
                ({
                    let p0 = me.save();
                    (me.eat(&Tok::Star)
                        && ((
                        me.word("as")
                        || me.refuse_past((me.line_of(l_i), me.here().1), |me| rule!(ImportStarAs, found = me.found()))?
                    ) || (me.committed(p0) && me.refuse_past((me.line_of(l_i), me.here().1), |me| rule!(ImportStarAs, found = me.found()))?))
                        && ({ let from = me.cur; (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)) && ({ let l_ns = Capture { from, to: me.cur };
                        ((
                        me.word("from")
                        || me.refuse_past((me.line_of(l_i), me.here().1), |me| rule!(ImportStarFrom, ns = me.text(l_ns), found = me.found()))?
                    ) || (me.committed(p0) && me.refuse_past((me.line_of(l_i), me.here().1), |me| rule!(ImportStarFrom, ns = me.text(l_ns), found = me.found()))?))
                        && (me._source(l_i)? || (me.committed(p0) && me.refuse((me.line_of(l_i), me.here().1), |me| rule!(ImportPathExpected, found = me.found()))?)) }) }))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (({ let _ = me.eat(&Tok::Type); true })
                        && (me.eat(&Tok::LBrace) || (me.committed(p0) && me.expected("LBrace")?))
                        && ((
                        ({
                            let p0 = me.save();
                            (me.eat(&Tok::RBrace)
                                && (me.refuse((me.line_of(l_i), me.here().1), |me| rule!(ImportEmpty))? || (me.committed(p0) && me.refuse((me.line_of(l_i), me.here().1), |me| rule!(ImportEmpty))?)))
                            || { me.back(p0); false }
                        })
                        || ({
                            let p0 = me.save();
                            (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RBrace) { break; } if !me._import_name()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::Import, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::Import, from); true })
                                && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?)))
                            || { me.back(p0); false }
                        })
                    ) || (me.committed(p0) && me.expected("\"\"")?))
                        && ((
                        me.word("from")
                        || me.refuse_past((me.line_of(l_i), me.here().1), |me| rule!(ImportFrom, found = me.found()))?
                    ) || (me.committed(p0) && me.refuse_past((me.line_of(l_i), me.here().1), |me| rule!(ImportFrom, found = me.found()))?))
                        && (me._source(l_i)? || (me.committed(p0) && me.refuse((me.line_of(l_i), me.here().1), |me| rule!(ImportPathExpected, found = me.found()))?)))
                    || { me.back(p0); false }
                })
            ) || (me.committed(p0) && me.expected("LBrace")?))
                && ({ let _ = me.eat(&Tok::Semi); true }) }) }))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::Import, open, start)?;
        }
        Ok(hit)
    }

    fn _import_name(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me._ident()?
                && ({ let _ = ({
                let p0 = me.save();
                (me.word("as")
                    && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }); true }))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::ImportName, open, start)?;
        }
        Ok(hit)
    }

    fn _decl_name(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = me._ident()?;
        if hit {
            me.closed(Hook::DeclName, open, start)?;
        }
        Ok(hit)
    }

    fn _source(&mut self, l_i: Capture) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = me.eat_if(matches!(me.peek(), Tok::Str(_)))
            || ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Ident(_)) && matches!(me.ahead(1), Tok::LParen))
                    && (me.eat_if(matches!(me.peek(), Tok::Ident(_))) || (me.committed(p0) && me.expected("\"_\"")?))
                    && (me._values()? || (me.committed(p0) && me.expected("LParen")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.flags.quote
                    && (me.splice() || (me.committed(p0) && me.expected("\"\\0\"")?)))
                || { me.back(p0); false }
            })
            || me.refuse((me.line_of(l_i), me.here().1), |me| rule!(ImportPathExpected, found = me.found()))?;
        if hit {
            me.closed(Hook::Source, open, start)?;
        }
        Ok(hit)
    }

    fn _type_decl(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Type)
                && (me._decl_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = me._decl_binder()?; true })
                && (me.eat(&Tok::Eq) || (me.committed(p0) && me.expected("Eq")?))
                && (({ let old = std::mem::replace(&mut me.flags.collect, true); let hit = me._type()?; me.flags.collect = old; hit }) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = me._rules()?; true })
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::TypeDecl, open, start)?;
        }
        Ok(hit)
    }

    fn _prop_decl(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.look(|me| Ok(({
                let p0 = me.save();
                (me.eat(&Tok::Type)
                    && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                    && ({ let _ = me._type_binder()?; true })
                    && (me.eat(&Tok::LParen) || (me.committed(p0) && me.expected("LParen")?)))
                || { me.back(p0); false }
            })))
                && (me.eat(&Tok::Type) || (me.committed(p0) && me.expected("Type")?))
                && (me._decl_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = me._type_binder()?; true })
                && (me._params()? || (me.committed(p0) && me.expected("LParen")?))
                && (me.eat(&Tok::Arrow) || (me.committed(p0) && me.expected("Arrow")?))
                && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me.eat(&Tok::Eq) || (me.committed(p0) && me.expected("Eq")?))
                && (me.eat(&Tok::LBrace) || (me.committed(p0) && me.expected("LBrace")?))
                && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RBrace) { break; } if !me._p_rule()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::PropDecl, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::PropDecl, from); true }) || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?))
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _p_rule(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (({ loop { let p = me.cur; if !me.eat_if(matches!(me.peek(), Tok::Doc(_))) || me.cur == p { break; } } true })
                && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = me._params()?; true })
                && (me.eat(&Tok::Where) || (me.committed(p0) && me.expected("Where")?))
                && (({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._expr()?; me.flags.nostruct = old; hit }) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _setting(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.word("setting")
                && (me._decl_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?))
                && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me.eat(&Tok::Eq) || (me.committed(p0) && me.expected("Eq")?))
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _global(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Let)
                && ({ let _ = me.eat(&Tok::Mut); true })
                && ({ let from = me.cur; (me._decl_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)) && ({ let l_n = Capture { from, to: me.cur };
                ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::Colon)
                    && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }); true })
                && ((
                me.eat(&Tok::Eq)
                || me.refuse((me.here().0, me.here().1), |me| rule!(GlobalNeedsInit, name = me.text(l_n)))?
            ) || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(GlobalNeedsInit, name = me.text(l_n)))?))
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && ({ let _ = me.eat(&Tok::Semi); true }) }) }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _fn_decl(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Fn)
                && ({ let from = me.cur; (me._decl_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)) && ({ let l_name = Capture { from, to: me.cur };
                ({ let _ = me._type_binder()?; true })
                && (({ let old = std::mem::replace(&mut me.flags.annotated, true); let hit = ({ let old = std::mem::replace(&mut me.flags.defaults, true); let hit = me._params()?; me.flags.defaults = old; hit }); me.flags.annotated = old; hit }) || (me.committed(p0) && me.expected("LParen")?))
                && ({ let _ = me._ret(l_name)?; true })
                && ({ let _ = ({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._clause()?; me.flags.nostruct = old; hit }); true })
                && ({ let _ = me._effects()?; true })
                && (me._skim_body()? || (me.committed(p0) && me.expected("LBrace")?))
                && ({ let _ = me._proof()?; true }) }) }))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::FnDecl, open, start)?;
        }
        Ok(hit)
    }

    fn _proof(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "proof") && matches!(me.ahead(1), Tok::LBrace))
                && (me.word("proof") || (me.committed(p0) && me.expected("\"proof\"")?))
                && (me.eat(&Tok::LBrace) || (me.committed(p0) && me.expected("LBrace")?))
                && ((
                ({
                    let p0 = me.save();
                    (matches!(me.peek(), Tok::RBrace)
                        && (me.refuse((me.here().0, me.here().1), |me| rule!(ProofEmpty))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ProofEmpty))?)))
                    || { me.back(p0); false }
                })
                || ({ let from = me.cur; loop { if matches!(me.peek(), Tok::RBrace) { break; } let p = me.cur; if !me._p_case()? { me.expected("\"case\"")?; } if me.cur == p { break; } me.laid(Form::Item, Group::Proof, p); } me.laid(Form::Lines, Group::Proof, from); true })
            ) || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _p_case(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.word("case")
                && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = (
                ({
                    let p0 = me.save();
                    (me.eat(&Tok::Dot)
                        && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (me.eat(&Tok::LParen)
                        && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                        && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
                    || { me.back(p0); false }
                })
            ); true })
                && (me.eat(&Tok::FatArrow) || (me.committed(p0) && me.expected("FatArrow")?))
                && (({ let from = me.cur; loop { if (matches!(me.peek(), Tok::Ident(w) if w == "case") || matches!(me.peek(), Tok::RBrace)) { break; } let p = me.cur; if !me._tac_item()? { me.refuse((me.here().0, me.here().1), |me| rule!(TacticExpected, found = me.found()))?; } if me.cur == p { break; } me.laid(Form::Item, Group::PCase, p); } me.laid(Form::Lines, Group::PCase, from); true }) || (me.committed(p0) && me.expected("\"\"")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _skim_body(&mut self) -> R {
        let me = self;
        if let Some(r) = me.skipped(Hook::SkimBody) {
            return r;
        }
        let open = me.mark();
        let start = me.cur;
        let hit = me._block()?;
        if hit {
            me.closed(Hook::SkimBody, open, start)?;
        }
        Ok(hit)
    }

    fn _test_body(&mut self) -> R {
        let me = self;
        if let Some(r) = me.skipped(Hook::TestBody) {
            return r;
        }
        let open = me.mark();
        let start = me.cur;
        let hit = me._block()?;
        if hit {
            me.closed(Hook::TestBody, open, start)?;
        }
        Ok(hit)
    }

    fn _gen_fn(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "gen") && matches!(me.ahead(1), Tok::Fn))
                && (me.word("gen") || (me.committed(p0) && me.expected("\"gen\"")?))
                && (me._fn_decl()? || (me.committed(p0) && me.expected("Fn")?)))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::GenFn, open, start)?;
        }
        Ok(hit)
    }

    fn _mut_fn(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Mut) && matches!(me.ahead(1), Tok::Fn))
                && (me.eat(&Tok::Mut) || (me.committed(p0) && me.expected("Mut")?))
                && (me._fn_decl()? || (me.committed(p0) && me.expected("Fn")?)))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::MutFn, open, start)?;
        }
        Ok(hit)
    }

    fn _type_binder(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Lt)
                && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::Gt) { break; } if !me._t_param()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::TypeBinder, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::TypeBinder, from); true }) || (me.committed(p0) && me.expected("\"\"")?))
                && (me._close()? || (me.committed(p0) && me.expected("Gt")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _t_param(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me._t_name()?
                && ({ let _ = me._ctor_hole()?; true })
                && ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::Colon)
                    && (me._t_bound()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                    && ({ let _ = (
                    (({
                        let p0 = me.save();
                        (me.eat(&Tok::Plus)
                            && (me._t_bound()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                        || { me.back(p0); false }
                    }) && ({ loop { let p = me.cur; if !({
                        let p0 = me.save();
                        (me.eat(&Tok::Plus)
                            && (me._t_bound()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                        || { me.back(p0); false }
                    }) || me.cur == p { break; } } true }))
                    || ({
                        let p0 = me.save();
                        (me.eat(&Tok::Eq)
                            && (me._const()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                        || { me.back(p0); false }
                    })
                ); true }))
                || { me.back(p0); false }
            }); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _t_bound(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me._ident()?
                && ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::Lt)
                    && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::Gt) { break; } if !me._assoc_fix()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::TBound, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::TBound, from); true }) || (me.committed(p0) && me.expected("\"\"")?))
                    && (me._close()? || (me.committed(p0) && me.expected("Gt")?)))
                || { me.back(p0); false }
            }); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _assoc_fix(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me._ident()?
                && (me.eat(&Tok::Eq) || (me.committed(p0) && me.expected("Eq")?))
                && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _ctor_hole(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Lt)
                && (me.word("_") || (me.committed(p0) && me.expected("\"_\"")?))
                && (me._close()? || (me.committed(p0) && me.expected("Gt")?)))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::CtorHole, open, start)?;
        }
        Ok(hit)
    }

    fn _decl_binder(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Lt)
                && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::Gt) { break; } if !me._d_param()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::DeclBinder, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::DeclBinder, from); true }) || (me.committed(p0) && me.expected("\"\"")?))
                && (me._close()? || (me.committed(p0) && me.expected("Gt")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _d_param(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me._t_name()?
                && ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::Colon)
                    && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }); true })
                && ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::Eq)
                    && (me._type_arg()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _t_name(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = me._ident()?;
        if hit {
            me.closed(Hook::TName, open, start)?;
        }
        Ok(hit)
    }

    fn _params(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::LParen)
                && ((
                me._alone()?
                || ({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !me._param()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::Params, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::Params, from); true })
            ) || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::Params, open, start)?;
        }
        Ok(hit)
    }

    fn _rules(&mut self) -> R {
        let me = self;
        let hit = (({
            let p0 = me.save();
            (me.eat(&Tok::Where)
                && ({ let _ = me._rule_name()?; true })
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        }) && ({ loop { let p = me.cur; if !({
            let p0 = me.save();
            (me.eat(&Tok::Where)
                && ({ let _ = me._rule_name()?; true })
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        }) || me.cur == p { break; } } true }));
        Ok(hit)
    }

    fn _rule_name(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.look(|me| Ok(({
                let p0 = me.save();
                (me._ident()?
                    && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?)))
                || { me.back(p0); false }
            })))
                && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _clause(&mut self) -> R {
        let me = self;
        let hit = (({
            let p0 = me.save();
            (me.eat(&Tok::Where)
                && ({ let _ = me._guard()?; true })
                && ({ let _ = me._rule_name()?; true })
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        }) && ({ loop { let p = me.cur; if !({
            let p0 = me.save();
            (me.eat(&Tok::Where)
                && ({ let _ = me._guard()?; true })
                && ({ let _ = me._rule_name()?; true })
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        }) || me.cur == p { break; } } true }));
        Ok(hit)
    }

    fn _guard(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.look(|me| Ok(({
                let p0 = me.save();
                (me._bound()?
                    && ({ loop { let p = me.cur; if !({
                    let p0 = me.save();
                    (me.eat(&Tok::Comma)
                        && (me._bound()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                    || { me.back(p0); false }
                }) || me.cur == p { break; } me.laid(Form::After, Group::Guard, p); } true })
                    && (me.eat(&Tok::FatArrow) || (me.committed(p0) && me.expected("FatArrow")?)))
                || { me.back(p0); false }
            })))
                && (me._bound()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ loop { let p = me.cur; if !({
                let p0 = me.save();
                (me.eat(&Tok::Comma)
                    && (me._bound()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }) || me.cur == p { break; } me.laid(Form::After, Group::Guard, p); } true })
                && (me.eat(&Tok::FatArrow) || (me.committed(p0) && me.expected("FatArrow")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _bound(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me._ident()?
                && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?))
                && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ loop { let p = me.cur; if !({
                let p0 = me.save();
                (me.eat(&Tok::Plus)
                    && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }) || me.cur == p { break; } } true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _param(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (({ let _ = (
                ({
                    let p0 = me.save();
                    (me.flags.annotated
                        && ({ loop { let p = me.cur; if !me._annotation()? || me.cur == p { break; } } true }))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (matches!(me.peek(), Tok::At)
                        && (me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationTarget))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationTarget))?)))
                    || { me.back(p0); false }
                })
            ); true })
                && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?))
                && ({ let _ = me._cap()?; true })
                && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = me._effects()?; true })
                && ({ let _ = me._rules()?; true })
                && ({ let _ = me._default()?; true }))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::Param, open, start)?;
        }
        Ok(hit)
    }

    fn _default(&mut self) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                (me.flags.defaults
                    && (me.eat(&Tok::Eq) || (me.committed(p0) && me.expected("Eq")?))
                    && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (matches!(me.peek(), Tok::Eq)
                    && (me.refuse((me.here().0, me.here().1), |me| rule!(ParamDefault))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ParamDefault))?)))
                || { me.back(p0); false }
            });
        Ok(hit)
    }

    fn _cap_word(&mut self) -> R {
        let me = self;
        let hit = me.word_if(matches!(me.peek(), Tok::Ident(w) if matches!(w.as_str(), "read" | "modify" | "consume")));
        Ok(hit)
    }

    fn _cap(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.look(|me| Ok(({
                let p0 = me.save();
                (me._cap_word()?
                    && ((
                    me.eat_if(matches!(me.peek(), Tok::Ident(_)))
                    || me.eat(&Tok::LParen)
                    || me.eat(&Tok::Fn)
                ) || (me.committed(p0) && me.expected("Fn")?)))
                || { me.back(p0); false }
            })))
                && (me._cap_word()? || (me.committed(p0) && me.expected("\"consume\"")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _ret(&mut self, l_name: Capture) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Arrow)
                && ((
                ({
                    let p0 = me.save();
                    ((matches!(me.peek(), Tok::Ident(w) if w == "consume") && (matches!(me.ahead(1), Tok::Ident(_)) || matches!(me.ahead(1), Tok::LParen) || matches!(me.ahead(1), Tok::Fn)))
                        && (me.refuse((me.here().0, me.here().1), |me| rule!(ConsumeResult))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ConsumeResult))?)))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (((matches!(me.peek(), Tok::Ident(w) if w == "read") || matches!(me.peek(), Tok::Ident(w) if w == "modify")) && (matches!(me.ahead(1), Tok::Ident(_)) || matches!(me.ahead(1), Tok::LParen) || matches!(me.ahead(1), Tok::Fn)))
                        && (me.refuse_past((me.here().0, me.here().1), |me| rule!(FreeFnCapability, name = me.text(l_name)))? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(FreeFnCapability, name = me.text(l_name)))?)))
                    || { me.back(p0); false }
                })
                || me._type()?
            ) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::Ret, open, start)?;
        }
        Ok(hit)
    }

    fn _extern(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "extern") && matches!(me.ahead(1), Tok::Fn))
                && (me.word("extern") || (me.committed(p0) && me.expected("\"extern\"")?))
                && (me.eat(&Tok::Fn) || (me.committed(p0) && me.expected("Fn")?))
                && (me._decl_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me._params()? || (me.committed(p0) && me.expected("LParen")?))
                && ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::Arrow)
                    && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }); true })
                && ((
                ({
                    let p0 = me.save();
                    (me.flags.exported
                        && ((
                        ({
                            let p0 = me.save();
                            (({ let _ = me._effects()?; true })
                                && (matches!(me.peek(), Tok::LBrace) || (me.committed(p0) && me.expected("LBrace")?))
                                && (me._block()? || (me.committed(p0) && me.expected("LBrace")?)))
                            || { me.back(p0); false }
                        })
                        || me.refuse((me.here().0, me.here().1), |me| rule!(ExportedExternBody))?
                    ) || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ExportedExternBody))?)))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (matches!(me.peek(), Tok::LBrace)
                        && (me.refuse((me.here().0, me.here().1), |me| rule!(ExternBody))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ExternBody))?)))
                    || { me.back(p0); false }
                })
                || ({ let _ = me.eat(&Tok::Semi); true })
            ) || (me.committed(p0) && me.expected("\"\"")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _foreign(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "extern") && matches!(me.ahead(1), Tok::Str(_)) && (matches!(me.ahead(2), Tok::Fn) || matches!(me.ahead(2), Tok::Type) || matches!(me.ahead(2), Tok::Impl)))
                && (me.word("extern") || (me.committed(p0) && me.expected("\"extern\"")?))
                && (me.eat_if(matches!(me.peek(), Tok::Str(_))) || (me.committed(p0) && me.expected("\"\\\"\"")?))
                && ((
                ({
                    let p0 = me.save();
                    (me.eat(&Tok::Type)
                        && (me._decl_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                        && ({ let _ = ({
                        let p0 = me.save();
                        (me.eat(&Tok::Eq)
                            && (({ let old = std::mem::replace(&mut me.flags.collect, true); let hit = me._record_type()?; me.flags.collect = old; hit }) || (me.committed(p0) && me.expected("LBrace")?)))
                        || { me.back(p0); false }
                    }); true })
                        && ({ let _ = me.eat(&Tok::Semi); true }))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (me.eat(&Tok::Fn)
                        && (me._decl_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                        && (me._params()? || (me.committed(p0) && me.expected("LParen")?))
                        && ({ let _ = ({
                        let p0 = me.save();
                        (me.eat(&Tok::Arrow)
                            && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                        || { me.back(p0); false }
                    }); true })
                        && ((
                        ({
                            let p0 = me.save();
                            (matches!(me.peek(), Tok::LBrace)
                                && (me.refuse((me.here().0, me.here().1), |me| rule!(ExternBody))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ExternBody))?)))
                            || { me.back(p0); false }
                        })
                        || ({ let _ = me.eat(&Tok::Semi); true })
                    ) || (me.committed(p0) && me.expected("\"\"")?)))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (me.eat(&Tok::Impl)
                        && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                        && (me.eat(&Tok::LBrace) || (me.committed(p0) && me.expected("LBrace")?))
                        && ((
                        me._alone()?
                        || ({ let from = me.cur; loop { if matches!(me.peek(), Tok::RBrace) { break; } let p = me.cur; if !me._foreign_item()? { me.expected("Fn")?; } if me.cur == p { break; } me.laid(Form::Item, Group::Foreign, p); } me.laid(Form::Lines, Group::Foreign, from); true })
                    ) || (me.committed(p0) && me.expected("\"\"")?))
                        && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?)))
                    || { me.back(p0); false }
                })
            ) || (me.committed(p0) && me.expected("Impl")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _foreign_item(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (({ loop { let p = me.cur; if !me.eat_if(matches!(me.peek(), Tok::Doc(_))) || me.cur == p { break; } } true })
                && ((
                matches!(me.peek(), Tok::RBrace)
                || ({
                    let p0 = me.save();
                    (matches!(me.peek(), Tok::At)
                        && (me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationTarget))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationTarget))?)))
                    || { me.back(p0); false }
                })
                || me._foreign_fn()?
            ) || (me.committed(p0) && me.expected("Fn")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _foreign_fn(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Fn)
                && ({ let from = me.cur; (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)) && ({ let l_name = Capture { from, to: me.cur };
                (me.eat(&Tok::LParen) || (me.committed(p0) && me.expected("LParen")?))
                && ((
                me._alone()?
                || ({
                    let p0 = me.save();
                    (me.look(|me| Ok(({
                        let p0 = me.save();
                        (({ let _ = me._self_cap()?; true })
                            && (me.eat(&Tok::Vself) || (me.committed(p0) && me.expected("Vself")?)))
                        || { me.back(p0); false }
                    })))
                        && (me._recv()? || (me.committed(p0) && me.expected("\"\"")?))
                        && (me.eat(&Tok::Vself) || (me.committed(p0) && me.expected("Vself")?))
                        && ({ let _ = ({
                        let p0 = me.save();
                        (me.eat(&Tok::Comma)
                            && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !me._param()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::ForeignFn, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::ForeignFn, from); true }) || (me.committed(p0) && me.expected("\"\"")?)))
                        || { me.back(p0); false }
                    }); true }))
                    || { me.back(p0); false }
                })
                || ({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !me._param()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::ForeignFn, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::ForeignFn, from); true })
            ) || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?))
                && ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::Arrow)
                    && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }); true })
                && ((
                ({
                    let p0 = me.save();
                    (matches!(me.peek(), Tok::LBrace)
                        && (me.refuse((me.here().0, me.here().1), |me| rule!(ExternBody))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ExternBody))?)))
                    || { me.back(p0); false }
                })
                || ({ let _ = me.eat(&Tok::Semi); true })
            ) || (me.committed(p0) && me.expected("\"\"")?)) }) }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _intrinsic(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "intrinsic") && matches!(me.ahead(1), Tok::Fn))
                && (me.word("intrinsic") || (me.committed(p0) && me.expected("\"intrinsic\"")?))
                && (me.eat(&Tok::Fn) || (me.committed(p0) && me.expected("Fn")?))
                && ({ let from = me.cur; (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)) && ({ let l_name = Capture { from, to: me.cur };
                ({ let _ = me._type_binder()?; true })
                && (me._params()? || (me.committed(p0) && me.expected("LParen")?))
                && ({ let _ = me._ret(l_name)?; true })
                && ({ let _ = me._rules()?; true })
                && ({ let _ = me._effects()?; true })
                && ({ let _ = me.eat(&Tok::Semi); true }) }) }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _intrinsic_type(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "intrinsic") && matches!(me.ahead(1), Tok::Type))
                && (me.word("intrinsic") || (me.committed(p0) && me.expected("\"intrinsic\"")?))
                && (me.eat(&Tok::Type) || (me.committed(p0) && me.expected("Type")?))
                && (me._decl_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = me._decl_binder()?; true })
                && ({ let _ = me._record_body()?; true })
                && ({ let _ = me._rules()?; true })
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _axiom(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "intrinsic") && matches!(me.ahead(1), Tok::Ident(w) if w == "theorem"))
                && (me.word("intrinsic") || (me.committed(p0) && me.expected("\"intrinsic\"")?))
                && (me.word("theorem") || (me.committed(p0) && me.expected("\"theorem\"")?))
                && (me._decl_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me._params()? || (me.committed(p0) && me.expected("LParen")?))
                && (me.eat(&Tok::Where) || (me.committed(p0) && me.expected("Where")?))
                && (({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._expr()?; me.flags.nostruct = old; hit }) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _measure(&mut self) -> R {
        let me = self;
        let from = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.word("decreases")
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        });
        if hit {
            me.laid(Form::Whole, Group::Measure, from);
        }
        Ok(hit)
    }

    fn _effects(&mut self) -> R {
        let me = self;
        let from = me.cur;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "effects") && matches!(me.ahead(1), Tok::Ident(_)))
                && (me.word("effects") || (me.committed(p0) && me.expected("\"effects\"")?))
                && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ loop { let p = me.cur; if !({
                let p0 = me.save();
                (me.eat(&Tok::Plus)
                    && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }) || me.cur == p { break; } } true }))
            || { me.back(p0); false }
        });
        if hit {
            me.laid(Form::Whole, Group::Effects, from);
        }
        Ok(hit)
    }

    fn _test(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "test") && matches!(me.ahead(1), Tok::Str(_)))
                && (me.word("test") || (me.committed(p0) && me.expected("\"test\"")?))
                && (me.eat_if(matches!(me.peek(), Tok::Str(_))) || (me.committed(p0) && me.expected("\"\\\"\"")?))
                && (me._test_body()? || (me.committed(p0) && me.expected("LBrace")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _bench(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "bench") && matches!(me.ahead(1), Tok::Str(_)))
                && (me.word("bench") || (me.committed(p0) && me.expected("\"bench\"")?))
                && (me.eat_if(matches!(me.peek(), Tok::Str(_))) || (me.committed(p0) && me.expected("\"\\\"\"")?))
                && (me._test_body()? || (me.committed(p0) && me.expected("LBrace")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _theorem(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "theorem") && matches!(me.ahead(1), Tok::Ident(_)))
                && (me.word("theorem") || (me.committed(p0) && me.expected("\"theorem\"")?))
                && (me._decl_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = me._type_binder()?; true })
                && (me._params()? || (me.committed(p0) && me.expected("LParen")?))
                && (me.eat(&Tok::Where) || (me.committed(p0) && me.expected("Where")?))
                && (({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._expr()?; me.flags.nostruct = old; hit }) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && (me._tactics()? || (me.committed(p0) && me.expected("LBrace")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _tactics(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::LBrace)
                && (({ let from = me.cur; loop { if matches!(me.peek(), Tok::RBrace) { break; } let p = me.cur; if !me._tac_item()? { me.refuse((me.here().0, me.here().1), |me| rule!(TacticExpected, found = me.found()))?; } if me.cur == p { break; } me.laid(Form::Item, Group::Tactics, p); } me.laid(Form::Lines, Group::Tactics, from); true }) || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _tac_item(&mut self) -> R {
        let me = self;
        let hit = me.eat(&Tok::Semi)
            || me._tactic()?;
        Ok(hit)
    }

    fn _tactic(&mut self) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                (me.word("intro")
                    && (me.eat(&Tok::LParen) || (me.committed(p0) && me.expected("LParen")?))
                    && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !me._ident()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::Tactic, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::Tactic, from); true }) || (me.committed(p0) && me.expected("\"\"")?))
                    && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                ((
                    me.word("exact")
                    || me.word("apply")
                )
                    && (({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._expr()?; me.flags.nostruct = old; hit }) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.word("rw")
                    && (me._lemmas()? || (me.committed(p0) && me.expected("LParen")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.word("simp")
                    && ({ let _ = me._lemmas()?; true }))
                || { me.back(p0); false }
            })
            || me.word("ring")
            || me.word("rfl")
            || me.word("omega")
            || me.word("bounds")
            || me.word("decide")
            || me.word("turns")
            || ({
                let p0 = me.save();
                (me.word("induction")
                    && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                    && (me._tac_arms()? || (me.committed(p0) && me.expected("LBrace")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.word("cases")
                    && (({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._expr()?; me.flags.nostruct = old; hit }) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                    && (me._tac_arms()? || (me.committed(p0) && me.expected("LBrace")?)))
                || { me.back(p0); false }
            })
            || me.refuse((me.here().0, me.here().1), |me| rule!(TacticExpected, found = me.found()))?;
        Ok(hit)
    }

    fn _lemmas(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::LParen)
                && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !me._expr()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?; } me.laid(Form::Element, Group::Lemmas, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::Lemmas, from); true }) || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _tac_arms(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::LBrace)
                && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RBrace) { break; } if !me._tac_arm()? { me.expected("False")?; } me.laid(Form::Element, Group::TacArms, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::TacArms, from); true }) || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _tac_arm(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((
                me._ident()?
                || me.eat(&Tok::True)
                || me.eat(&Tok::False)
            )
                && ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::LParen)
                    && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !me._ident()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::TacArm, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::TacArm, from); true }) || (me.committed(p0) && me.expected("\"\"")?))
                    && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
                || { me.back(p0); false }
            }); true })
                && ({ loop { let p = me.cur; if !({
                let p0 = me.save();
                (me.eat(&Tok::Comma)
                    && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }) || me.cur == p { break; } me.laid(Form::After, Group::TacArm, p); } true })
                && (me.eat(&Tok::FatArrow) || (me.committed(p0) && me.expected("FatArrow")?))
                && (({ let from = me.cur; loop { if (matches!(me.peek(), Tok::Comma) || matches!(me.peek(), Tok::RBrace)) { break; } let p = me.cur; if !me._tac_item()? { me.refuse((me.here().0, me.here().1), |me| rule!(TacticExpected, found = me.found()))?; } if me.cur == p { break; } me.laid(Form::Item, Group::TacArm, p); } me.laid(Form::Lines, Group::TacArm, from); true }) || (me.committed(p0) && me.expected("\"\"")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _protocol(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Protocol)
                && ({ let from = me.cur; (me._decl_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)) && ({ let l_pname = Capture { from, to: me.cur };
                ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::Colon)
                    && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                    && ({ loop { let p = me.cur; if !({
                    let p0 = me.save();
                    (me.eat(&Tok::Plus)
                        && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                    || { me.back(p0); false }
                }) || me.cur == p { break; } } true }))
                || { me.back(p0); false }
            }); true })
                && (me.eat(&Tok::LBrace) || (me.committed(p0) && me.expected("LBrace")?))
                && ((
                me._alone()?
                || ({
                    let p0 = me.save();
                    (({ let from = me.cur; loop { if me.look(|me| Ok(({
                            let p0 = me.save();
                            (({ loop { let p = me.cur; if !me.eat_if(matches!(me.peek(), Tok::Doc(_))) || me.cur == p { break; } } true })
                                && (!matches!(me.peek(), Tok::Type) || (me.committed(p0) && me.expected("\"\"")?)))
                            || { me.back(p0); false }
                        }))) { break; } let p = me.cur; if !me._p_assoc()? { me.expected("Type")?; } if me.cur == p { break; } me.laid(Form::Item, Group::Protocol, p); } me.laid(Form::Lines, Group::Protocol, from); true })
                        && (({ let from = me.cur; loop { if matches!(me.peek(), Tok::RBrace) { break; } let p = me.cur; if !me._p_item(l_pname)? { me.expected("Fn")?; } if me.cur == p { break; } me.laid(Form::Item, Group::Protocol, p); } me.laid(Form::Lines, Group::Protocol, from); true }) || (me.committed(p0) && me.expected("\"\"")?)))
                    || { me.back(p0); false }
                })
            ) || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?)) }) }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _p_assoc(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (({ loop { let p = me.cur; if !me.eat_if(matches!(me.peek(), Tok::Doc(_))) || me.cur == p { break; } } true })
                && (me.eat(&Tok::Type) || (me.committed(p0) && me.expected("Type")?))
                && (me._t_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = (
                ({
                    let p0 = me.save();
                    (me.eat(&Tok::Colon)
                        && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (me.eat(&Tok::Eq)
                        && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                    || { me.back(p0); false }
                })
            ); true })
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _p_item(&mut self, l_pname: Capture) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (({ loop { let p = me.cur; if !me.eat_if(matches!(me.peek(), Tok::Doc(_))) || me.cur == p { break; } } true })
                && ((
                matches!(me.peek(), Tok::RBrace)
                || ({
                    let p0 = me.save();
                    (matches!(me.peek(), Tok::At)
                        && (me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationTarget))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationTarget))?)))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (({ let from = me.cur; me.eat(&Tok::Type) && ({ let l_t = Capture { from, to: me.cur };
                        ({ let from = me.cur; (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)) && ({ let l_n = Capture { from, to: me.cur };
                        (me.refuse((me.line_of(l_t), me.col_of(l_t)), |me| rule!(AssocTypeAfterMethods, aname = me.text(l_n), name = me.text(l_pname)))? || (me.committed(p0) && me.refuse((me.line_of(l_t), me.col_of(l_t)), |me| rule!(AssocTypeAfterMethods, aname = me.text(l_n), name = me.text(l_pname)))?)) }) }) }) }))
                    || { me.back(p0); false }
                })
                || me._p_let()?
                || me._p_theorem()?
                || me._p_derive()?
                || me._p_operator()?
                || me._p_method()?
            ) || (me.committed(p0) && me.expected("Fn")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _p_theorem(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "theorem") && matches!(me.ahead(1), Tok::Ident(_)))
                && (me.word("theorem") || (me.committed(p0) && me.expected("\"theorem\"")?))
                && (me._decl_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = me._type_binder()?; true })
                && (me._params()? || (me.committed(p0) && me.expected("LParen")?))
                && (me.eat(&Tok::Where) || (me.committed(p0) && me.expected("Where")?))
                && (({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._expr()?; me.flags.nostruct = old; hit }) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && ({ let _ = me._tactics()?; true })
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _p_derive(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "derive") && matches!(me.ahead(1), Tok::Ident(_)))
                && (me.word("derive") || (me.committed(p0) && me.expected("\"derive\"")?))
                && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me.eat(&Tok::LBrace) || (me.committed(p0) && me.expected("LBrace")?))
                && (me._d_start()? || (me.committed(p0) && me.expected("\"start\"")?))
                && (me._d_field()? || (me.committed(p0) && me.expected("\"field\"")?))
                && ({ let _ = me._d_stop()?; true })
                && ({ let _ = me._d_finish()?; true })
                && ({ let _ = me._d_apart()?; true })
                && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?))
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _d_start(&mut self) -> R {
        let me = self;
        let from = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.word("start")
                && ({ let _ = me._d_binders()?; true })
                && (me.eat(&Tok::FatArrow) || (me.committed(p0) && me.expected("FatArrow")?))
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        });
        if hit {
            me.laid(Form::Whole, Group::DStart, from);
        }
        Ok(hit)
    }

    fn _d_field(&mut self) -> R {
        let me = self;
        let from = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.word("field")
                && (me._d_binders()? || (me.committed(p0) && me.expected("LParen")?))
                && (me.eat(&Tok::FatArrow) || (me.committed(p0) && me.expected("FatArrow")?))
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        });
        if hit {
            me.laid(Form::Whole, Group::DField, from);
        }
        Ok(hit)
    }

    fn _d_stop(&mut self) -> R {
        let me = self;
        let from = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.word("stop")
                && (me.eat(&Tok::If) || (me.committed(p0) && me.expected("If")?))
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        });
        if hit {
            me.laid(Form::Whole, Group::DStop, from);
        }
        Ok(hit)
    }

    fn _d_finish(&mut self) -> R {
        let me = self;
        let from = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.word("finish")
                && ({ let _ = me._d_binders()?; true })
                && (me.eat(&Tok::FatArrow) || (me.committed(p0) && me.expected("FatArrow")?))
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        });
        if hit {
            me.laid(Form::Whole, Group::DFinish, from);
        }
        Ok(hit)
    }

    fn _d_apart(&mut self) -> R {
        let me = self;
        let from = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.word("apart")
                && ({ let _ = me._d_binders()?; true })
                && (me.eat(&Tok::FatArrow) || (me.committed(p0) && me.expected("FatArrow")?))
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        });
        if hit {
            me.laid(Form::Whole, Group::DApart, from);
        }
        Ok(hit)
    }

    fn _d_binders(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::LParen)
                && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ loop { let p = me.cur; if !({
                let p0 = me.save();
                (me.eat(&Tok::Comma)
                    && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }) || me.cur == p { break; } me.laid(Form::After, Group::DBinders, p); } true })
                && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _p_operator(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "operator") && (matches!(me.ahead(1), Tok::Ident(_)) || matches!(me.ahead(1), Tok::Minus) || matches!(me.ahead(1), Tok::Tilde)))
                && (me.word("operator") || (me.committed(p0) && me.expected("\"operator\"")?))
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && (me.eat(&Tok::FatArrow) || (me.committed(p0) && me.expected("FatArrow")?))
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _p_let(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Let)
                && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?))
                && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _p_method(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Fn)
                && (me._p_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = me._type_binder()?; true })
                && (me.eat(&Tok::LParen) || (me.committed(p0) && me.expected("LParen")?))
                && (me._m_params()? || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?))
                && ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::Arrow)
                    && ({ let _ = me._r_cap()?; true })
                    && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }); true })
                && ({ let _ = me._rules()?; true })
                && ({ let _ = me._effects()?; true })
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::PMethod, open, start)?;
        }
        Ok(hit)
    }

    fn _p_name(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = me._decl_name()?;
        if hit {
            me.closed(Hook::PName, open, start)?;
        }
        Ok(hit)
    }

    fn _m_name(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = me._ident()?;
        if hit {
            me.closed(Hook::MName, open, start)?;
        }
        Ok(hit)
    }

    fn _m_params(&mut self) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                (me.look(|me| Ok(({
                    let p0 = me.save();
                    (({ let _ = me._self_cap()?; true })
                        && (me.eat(&Tok::Vself) || (me.committed(p0) && me.expected("Vself")?)))
                    || { me.back(p0); false }
                })))
                    && (me._recv()? || (me.committed(p0) && me.expected("\"\"")?))
                    && (me.eat(&Tok::Vself) || (me.committed(p0) && me.expected("Vself")?))
                    && ({ let _ = ({
                    let p0 = me.save();
                    (me.eat(&Tok::Colon)
                        && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                    || { me.back(p0); false }
                }); true })
                    && ({ let _ = ({
                    let p0 = me.save();
                    (me.eat(&Tok::Comma)
                        && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !me._m_param()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::MParams, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::MParams, from); true }) || (me.committed(p0) && me.expected("\"\"")?)))
                    || { me.back(p0); false }
                }); true }))
                || { me.back(p0); false }
            })
            || ({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !me._m_param()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::MParams, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::MParams, from); true });
        Ok(hit)
    }

    fn _m_param(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (({ let _ = ({
                let p0 = me.save();
                (matches!(me.peek(), Tok::At)
                    && (me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationTarget))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationTarget))?)))
                || { me.back(p0); false }
            }); true })
                && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?))
                && ({ let _ = me._cap()?; true })
                && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = me._effects()?; true })
                && ({ let _ = ({
                let p0 = me.save();
                (matches!(me.peek(), Tok::Eq)
                    && (me.refuse((me.here().0, me.here().1), |me| rule!(ParamDefault))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ParamDefault))?)))
                || { me.back(p0); false }
            }); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _recv(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({ let _ = me._self_cap()?; true });
        if hit {
            me.closed(Hook::Recv, open, start)?;
        }
        Ok(hit)
    }

    fn _self_cap(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.look(|me| Ok(({
                let p0 = me.save();
                (me._cap_word()?
                    && (me.eat(&Tok::Vself) || (me.committed(p0) && me.expected("Vself")?)))
                || { me.back(p0); false }
            })))
                && (me._cap_word()? || (me.committed(p0) && me.expected("\"consume\"")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _r_cap(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Ident(w) if w == "consume") && (matches!(me.ahead(1), Tok::Ident(_)) || matches!(me.ahead(1), Tok::LParen) || matches!(me.ahead(1), Tok::Fn)))
                    && (me.refuse((me.here().0, me.here().1), |me| rule!(ConsumeResult))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ConsumeResult))?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (((matches!(me.peek(), Tok::Ident(w) if w == "read") || matches!(me.peek(), Tok::Ident(w) if w == "modify")) && (matches!(me.ahead(1), Tok::Ident(_)) || matches!(me.ahead(1), Tok::LParen) || matches!(me.ahead(1), Tok::Fn)))
                    && ((
                    me.word("read")
                    || me.word("modify")
                ) || (me.committed(p0) && me.expected("\"modify\"")?)))
                || { me.back(p0); false }
            });
        if hit {
            me.closed(Hook::RCap, open, start)?;
        }
        Ok(hit)
    }

    fn _contract(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.look(|me| Ok(me._contract_head()?))
                && (me.word("contract") || (me.committed(p0) && me.expected("\"contract\"")?))
                && ({ let from = me.cur; (me._c_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)) && ({ let l_cname = Capture { from, to: me.cur };
                (me.eat(&Tok::LBrace) || (me.committed(p0) && me.expected("LBrace")?))
                && ((
                me._alone()?
                || ({ let from = me.cur; loop { if (matches!(me.peek(), Tok::RBrace) || matches!(me.peek(), Tok::Eof)) { break; } let p = me.cur; if !me._c_item(l_cname)? { me.refuse((me.here().0, me.here().1), |me| rule!(ContractMemberExpected, name = me.text(l_cname), found = me.found()))?; } if me.cur == p { break; } me.laid(Form::Item, Group::Contract, p); } me.laid(Form::Lines, Group::Contract, from); true })
            ) || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?)) }) }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _c_name(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = me._ident()?;
        if hit {
            me.closed(Hook::CName, open, start)?;
        }
        Ok(hit)
    }

    fn _c_item(&mut self, l_cname: Capture) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (({ loop { let p = me.cur; if !me.eat_if(matches!(me.peek(), Tok::Doc(_))) || me.cur == p { break; } } true })
                && ((
                matches!(me.peek(), Tok::RBrace)
                || ({
                    let p0 = me.save();
                    (matches!(me.peek(), Tok::At)
                        && (me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationTarget))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationTarget))?)))
                    || { me.back(p0); false }
                })
                || me._c_let()?
                || me._c_fn()?
                || me.refuse((me.here().0, me.here().1), |me| rule!(ContractMemberExpected, name = me.text(l_cname), found = me.found()))?
            ) || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ContractMemberExpected, name = me.text(l_cname), found = me.found()))?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _c_let(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Let)
                && ({ let from = me.cur; (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)) && ({ let l_m = Capture { from, to: me.cur };
                ((
                me.eat(&Tok::Colon)
                || me.refuse((me.here().0, me.here().1), |me| rule!(ContractMemberNeedsType, name = me.text(l_m)))?
            ) || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ContractMemberNeedsType, name = me.text(l_m)))?))
                && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::Eq)
                    && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
                || { me.back(p0); false }
            }); true })
                && ({ let _ = me.eat(&Tok::Semi); true }) }) }))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::CLet, open, start)?;
        }
        Ok(hit)
    }

    fn _c_fn(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Fn)
                && ((
                ({
                    let p0 = me.save();
                    (me.eat(&Tok::Star)
                        && (me.eat(&Tok::LParen) || (me.committed(p0) && me.expected("LParen")?))
                        && ((
                        me._alone()?
                        || me.eat(&Tok::DotDot)
                        || ({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !me._c_param()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::CFn, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::CFn, from); true })
                    ) || (me.committed(p0) && me.expected("\"\"")?))
                        && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?))
                        && ({ let _ = ({
                        let p0 = me.save();
                        (me.eat(&Tok::Arrow)
                            && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                        || { me.back(p0); false }
                    }); true })
                        && ({ let _ = ({
                        let p0 = me.save();
                        (matches!(me.peek(), Tok::Eq)
                            && (me.refuse((me.here().0, me.here().1), |me| rule!(ContractOpenRuleDefault))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ContractOpenRuleDefault))?)))
                        || { me.back(p0); false }
                    }); true })
                        && ({ let _ = me.eat(&Tok::Semi); true }))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (({ let from = me.cur; me._ident()? && ({ let l_m = Capture { from, to: me.cur };
                        (me.eat(&Tok::LParen) || (me.committed(p0) && me.expected("LParen")?))
                        && ((
                        me._alone()?
                        || ({
                            let p0 = me.save();
                            (matches!(me.peek(), Tok::DotDot)
                                && (me.refuse((me.here().0, me.here().1), |me| rule!(ContractMemberParams, name = me.text(l_m)))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ContractMemberParams, name = me.text(l_m)))?)))
                            || { me.back(p0); false }
                        })
                        || ({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !me._c_param()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::CFn, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::CFn, from); true })
                    ) || (me.committed(p0) && me.expected("\"\"")?))
                        && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?))
                        && ({ let _ = ({
                        let p0 = me.save();
                        (me.eat(&Tok::Arrow)
                            && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                        || { me.back(p0); false }
                    }); true })
                        && ({ let _ = ({
                        let p0 = me.save();
                        (me.eat(&Tok::Eq)
                            && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
                        || { me.back(p0); false }
                    }); true })
                        && ({ let _ = me.eat(&Tok::Semi); true }) }) }))
                    || { me.back(p0); false }
                })
            ) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::CFn, open, start)?;
        }
        Ok(hit)
    }

    fn _c_param(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me._ident()?
                && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?))
                && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _impl(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Impl)
                && ({ let _ = me._type_binder()?; true })
                && ((
                ({
                    let p0 = me.save();
                    ((matches!(me.peek(), Tok::Ident(_)) && matches!(me.ahead(1), Tok::For))
                        && ({ let from = me.cur; (me._i_proto()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)) && ({ let l_proto = Capture { from, to: me.cur };
                        (me.eat(&Tok::For) || (me.committed(p0) && me.expected("For")?))
                        && ({ let from = me.cur; (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)) && ({ let l_ty = Capture { from, to: me.cur };
                        (me.eat(&Tok::LBrace) || (me.committed(p0) && me.expected("LBrace")?))
                        && (({ let old = std::mem::replace(&mut me.flags.methods, false); let hit = (
                        me._alone()?
                        || ({ let from = me.cur; loop { if matches!(me.peek(), Tok::RBrace) { break; } let p = me.cur; if !me._i_item(l_proto, l_ty)? { me.expected("Fn")?; } if me.cur == p { break; } me.laid(Form::Item, Group::Impl, p); } me.laid(Form::Lines, Group::Impl, from); true })
                    ); me.flags.methods = old; hit }) || (me.committed(p0) && me.expected("\"\"")?))
                        && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?)) }) }) }) }))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (({ let from = me.cur; me._type()? && ({ let l_ty = Capture { from, to: me.cur };
                        (me._own_body()? || (me.committed(p0) && me.expected("LBrace")?)) }) }))
                    || { me.back(p0); false }
                })
            ) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _i_proto(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = me._ident()?;
        if hit {
            me.closed(Hook::IProto, open, start)?;
        }
        Ok(hit)
    }

    fn _own_body(&mut self) -> R {
        let me = self;
        if let Some(r) = me.skipped(Hook::OwnBody) {
            return r;
        }
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::LBrace)
                && ((
                me._alone()?
                || ({ let from = me.cur; loop { if matches!(me.peek(), Tok::RBrace) { break; } let p = me.cur; if !me._o_item()? { me.expected("Fn")?; } if me.cur == p { break; } me.laid(Form::Item, Group::OwnBody, p); } me.laid(Form::Lines, Group::OwnBody, from); true })
            ) || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?)))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::OwnBody, open, start)?;
        }
        Ok(hit)
    }

    fn _i_bind(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me._i_head()?
                && (me.eat(&Tok::Eq) || (me.committed(p0) && me.expected("Eq")?))
                && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::IBind, open, start)?;
        }
        Ok(hit)
    }

    fn _i_head(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Type)
                && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::IHead, open, start)?;
        }
        Ok(hit)
    }

    fn _i_item(&mut self, l_proto: Capture, l_ty: Capture) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (({ loop { let p = me.cur; if !me.eat_if(matches!(me.peek(), Tok::Doc(_))) || me.cur == p { break; } } true })
                && ((
                matches!(me.peek(), Tok::RBrace)
                || ({
                    let p0 = me.save();
                    (matches!(me.peek(), Tok::At)
                        && (me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationTarget))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationTarget))?)))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (me.flags.methods
                        && ({ let from = me.cur; (me.eat(&Tok::Type) || (me.committed(p0) && me.expected("Type")?)) && ({ let l_t = Capture { from, to: me.cur };
                        ({ let from = me.cur; (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)) && ({ let l_n = Capture { from, to: me.cur };
                        (me.refuse((me.line_of(l_t), me.col_of(l_t)), |me| rule!(ImplAssocTypeOrder, aname = me.text(l_n), protocol = me.text(l_proto), ty = me.text(l_ty)))? || (me.committed(p0) && me.refuse((me.line_of(l_t), me.col_of(l_t)), |me| rule!(ImplAssocTypeOrder, aname = me.text(l_n), protocol = me.text(l_proto), ty = me.text(l_ty)))?)) }) }) }) }))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (me._i_bind()?
                        && ({ let _ = me.eat(&Tok::Semi); true }))
                    || { me.back(p0); false }
                })
                || me._i_let()?
                || me._i_theorem()?
                || me._i_method()?
            ) || (me.committed(p0) && me.expected("Fn")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _i_theorem(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "theorem") && matches!(me.ahead(1), Tok::Ident(_)))
                && (me.word("theorem") || (me.committed(p0) && me.expected("\"theorem\"")?))
                && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me._tactics()? || (me.committed(p0) && me.expected("LBrace")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _i_let(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Let)
                && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?))
                && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me.eat(&Tok::Eq) || (me.committed(p0) && me.expected("Eq")?))
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _i_method(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Ident(w) if w == "intrinsic") && matches!(me.ahead(1), Tok::Fn))
                    && (me.word("intrinsic") || (me.committed(p0) && me.expected("\"intrinsic\"")?))
                    && (me._i_sig()? || (me.committed(p0) && me.expected("Fn")?))
                    && ({ let _ = me.eat(&Tok::Semi); true }))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me._i_sig()?
                    && ({ let _ = me._effects()?; true })
                    && (me._skim_body()? || (me.committed(p0) && me.expected("LBrace")?)))
                || { me.back(p0); false }
            });
        if hit {
            me.closed(Hook::IMethod, open, start)?;
        }
        Ok(hit)
    }

    fn _i_sig(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Fn)
                && (me._m_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = me._type_binder()?; true })
                && (me.eat(&Tok::LParen) || (me.committed(p0) && me.expected("LParen")?))
                && (me._m_params()? || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?))
                && ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::Arrow)
                    && ({ let _ = me._r_cap()?; true })
                    && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                    && ({ let _ = ({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._clause()?; me.flags.nostruct = old; hit }); true }))
                || { me.back(p0); false }
            }); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _o_item(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (({ loop { let p = me.cur; if !me.eat_if(matches!(me.peek(), Tok::Doc(_))) || me.cur == p { break; } } true })
                && ((
                matches!(me.peek(), Tok::RBrace)
                || ({
                    let p0 = me.save();
                    (matches!(me.peek(), Tok::At)
                        && (me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationTarget))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationTarget))?)))
                    || { me.back(p0); false }
                })
                || me._o_intrinsic()?
                || me._o_fn()?
            ) || (me.committed(p0) && me.expected("Fn")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _o_intrinsic(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "intrinsic") && matches!(me.ahead(1), Tok::Fn))
                && (me.word("intrinsic") || (me.committed(p0) && me.expected("\"intrinsic\"")?))
                && (me.eat(&Tok::Fn) || (me.committed(p0) && me.expected("Fn")?))
                && ({ let from = me.cur; (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)) && ({ let l_name = Capture { from, to: me.cur };
                ({ let _ = me._type_binder()?; true })
                && (me.eat(&Tok::LParen) || (me.committed(p0) && me.expected("LParen")?))
                && ((
                me._alone()?
                || ({
                    let p0 = me.save();
                    (me.look(|me| Ok(({
                        let p0 = me.save();
                        (({ let _ = me._self_cap()?; true })
                            && (me.eat(&Tok::Vself) || (me.committed(p0) && me.expected("Vself")?)))
                        || { me.back(p0); false }
                    })))
                        && (me._recv()? || (me.committed(p0) && me.expected("\"\"")?))
                        && (me.eat(&Tok::Vself) || (me.committed(p0) && me.expected("Vself")?))
                        && ({ let _ = ({
                        let p0 = me.save();
                        (me.eat(&Tok::Comma)
                            && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !me._param()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::OIntrinsic, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::OIntrinsic, from); true }) || (me.committed(p0) && me.expected("\"\"")?)))
                        || { me.back(p0); false }
                    }); true }))
                    || { me.back(p0); false }
                })
                || ({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !me._param()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::OIntrinsic, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::OIntrinsic, from); true })
            ) || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?))
                && ({ let _ = me._ret(l_name)?; true })
                && ({ let _ = me._clause()?; true })
                && ({ let _ = me.eat(&Tok::Semi); true }) }) }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _o_fn(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Fn)
                && ({ let from = me.cur; (me._o_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)) && ({ let l_name = Capture { from, to: me.cur };
                ({ let _ = me._type_binder()?; true })
                && (me.eat(&Tok::LParen) || (me.committed(p0) && me.expected("LParen")?))
                && ((
                ({
                    let p0 = me.save();
                    (me.look(|me| Ok(({
                        let p0 = me.save();
                        (({ let _ = me._self_cap()?; true })
                            && (me.eat(&Tok::Vself) || (me.committed(p0) && me.expected("Vself")?)))
                        || { me.back(p0); false }
                    })))
                        && (me._recv()? || (me.committed(p0) && me.expected("\"\"")?))
                        && (me.eat(&Tok::Vself) || (me.committed(p0) && me.expected("Vself")?))
                        && ({ let _ = ({
                        let p0 = me.save();
                        (me.eat(&Tok::Comma)
                            && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !({ let old = std::mem::replace(&mut me.flags.defaults, true); let hit = me._param()?; me.flags.defaults = old; hit }) { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::OFn, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::OFn, from); true }) || (me.committed(p0) && me.expected("\"\"")?)))
                        || { me.back(p0); false }
                    }); true })
                        && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?))
                        && ({ let _ = ({
                        let p0 = me.save();
                        (me.eat(&Tok::Arrow)
                            && ({ let _ = me._r_cap()?; true })
                            && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                        || { me.back(p0); false }
                    }); true }))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    ((
                        me._alone()?
                        || ({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !({ let old = std::mem::replace(&mut me.flags.defaults, true); let hit = me._param()?; me.flags.defaults = old; hit }) { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::OFn, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::OFn, from); true })
                    )
                        && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?))
                        && ({ let _ = me._ret(l_name)?; true }))
                    || { me.back(p0); false }
                })
            ) || (me.committed(p0) && me.expected("\"\"")?))
                && ({ let _ = ({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._clause()?; me.flags.nostruct = old; hit }); true })
                && ({ let _ = me._effects()?; true })
                && (me._skim_body()? || (me.committed(p0) && me.expected("LBrace")?)) }) }))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::OFn, open, start)?;
        }
        Ok(hit)
    }

    fn _o_name(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = me._ident()?;
        if hit {
            me.closed(Hook::OName, open, start)?;
        }
        Ok(hit)
    }

    pub(super) fn _type(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me._inter()?
                && ({ loop { let p = me.cur; if !({
                let p0 = me.save();
                (me.eat(&Tok::Pipe)
                    && (me._inter()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }) || me.cur == p { break; } } true }))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::Type, open, start)?;
        }
        Ok(hit)
    }

    fn _inter(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me._type_atom()?
                && ({ loop { let p = me.cur; if !({
                let p0 = me.save();
                (me.eat(&Tok::Amp)
                    && (me._type_atom()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }) || me.cur == p { break; } } true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _type_atom(&mut self) -> R {
        let me = self;
        if me.depth >= 1024 {
            return me.refuse((me.here().0, me.here().1), |me| rule!(NestingTooDeep, max = "1024"));
        }
        me.depth += 1;
        let hit = me._record_type()?
            || me._fn_type()?
            || me._literal()?
            || me._tuple_type()?
            || me._any_type()?
            || me._dotted_type()?
            || me._named_type()?;
        me.depth -= 1;
        Ok(hit)
    }

    fn _tuple_type(&mut self) -> R {
        let me = self;
        let open = me.open(Kind::TupleType);
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::LParen)
                && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ loop { let p = me.cur; if !({
                let p0 = me.save();
                (me.eat(&Tok::Comma)
                    && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }) || me.cur == p { break; } me.laid(Form::After, Group::TupleType, p); } true })
                && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
            || { me.back(p0); false }
        });
        me.close(open, hit);
        Ok(hit)
    }

    fn _any_type(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(w) if w == "any") && matches!(me.ahead(1), Tok::Ident(_)))
                && (me.word("any") || (me.committed(p0) && me.expected("\"any\"")?))
                && ((
                ({
                    let p0 = me.save();
                    ((matches!(me.peek(), Tok::Ident(_)) && matches!(me.ahead(1), Tok::Dot))
                        && (me.eat_if(matches!(me.peek(), Tok::Ident(_))) || (me.committed(p0) && me.expected("\"_\"")?))
                        && ((({
                        let p0 = me.save();
                        (me.eat(&Tok::Dot)
                            && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                        || { me.back(p0); false }
                    }) && ({ loop { let p = me.cur; if !({
                        let p0 = me.save();
                        (me.eat(&Tok::Dot)
                            && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                        || { me.back(p0); false }
                    }) || me.cur == p { break; } } true })) || (me.committed(p0) && me.expected("Dot")?)))
                    || { me.back(p0); false }
                })
                || me._type_name()?
            ) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::Lt)
                    && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::Gt) { break; } if !me._assoc_fix()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::AnyType, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::AnyType, from); true }) || (me.committed(p0) && me.expected("\"\"")?))
                    && (me._close()? || (me.committed(p0) && me.expected("Gt")?)))
                || { me.back(p0); false }
            }); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _literal(&mut self) -> R {
        let me = self;
        let hit = me.eat_if(matches!(me.peek(), Tok::Str(_)))
            || ({
                let p0 = me.save();
                (({ let _ = me.eat(&Tok::Minus); true })
                    && (me.eat_if(matches!(me.peek(), Tok::Int(_))) || (me.committed(p0) && me.expected("\"\"")?)))
                || { me.back(p0); false }
            })
            || me.eat(&Tok::True)
            || me.eat(&Tok::False);
        Ok(hit)
    }

    fn _type_arg(&mut self) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                (matches!(me.peek(), Tok::LParen)
                    && (me.attempt(|me| Ok(({
                    let p0 = me.save();
                    (me._tuple_type()?
                        && (!(matches!(me.peek(), Tok::Plus) || matches!(me.peek(), Tok::Minus) || matches!(me.peek(), Tok::Star) || matches!(me.peek(), Tok::Slash) || matches!(me.peek(), Tok::Percent)) || (me.committed(p0) && me.expected("\"\"")?)))
                    || { me.back(p0); false }
                }))) || (me.committed(p0) && me.expected("LParen")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.look(|me| Ok((
                    ({
                        let p0 = me.save();
                        (me.eat_if(matches!(me.peek(), Tok::Int(0..)))
                            && (!matches!(me.peek(), Tok::Pipe) || (me.committed(p0) && me.expected("\"\"")?)))
                        || { me.back(p0); false }
                    })
                    || me.eat(&Tok::LParen)
                    || ({
                        let p0 = me.save();
                        ((
                            me.word("min")
                            || me.word("max")
                        )
                            && (me.eat(&Tok::LParen) || (me.committed(p0) && me.expected("LParen")?)))
                        || { me.back(p0); false }
                    })
                    || ({
                        let p0 = me.save();
                        (me.eat_if(matches!(me.peek(), Tok::Ident(_)))
                            && ({ let _ = ({
                            let p0 = me.save();
                            (me.eat(&Tok::Dot)
                                && (me.eat_if(matches!(me.peek(), Tok::Ident(_))) || (me.committed(p0) && me.expected("\"_\"")?)))
                            || { me.back(p0); false }
                        }); true })
                            && ((
                            me.eat(&Tok::Plus)
                            || me.eat(&Tok::Minus)
                            || me.eat(&Tok::Star)
                            || me.eat(&Tok::Slash)
                            || me.eat(&Tok::Percent)
                        ) || (me.committed(p0) && me.expected("Percent")?)))
                        || { me.back(p0); false }
                    })
                )))
                    && (me._const()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                ((
                    me.eat(&Tok::True)
                    || me.eat(&Tok::False)
                )
                    && (!matches!(me.peek(), Tok::Pipe) || (me.committed(p0) && me.expected("\"\"")?)))
                || { me.back(p0); false }
            })
            || me.eat(&Tok::Vself)
            || me._type()?;
        Ok(hit)
    }

    fn _const(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me._c_term()?
                && ({ loop { let p = me.cur; if !({
                let p0 = me.save();
                ((
                    me.eat(&Tok::Plus)
                    || me.eat(&Tok::Minus)
                )
                    && (me._c_term()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }) || me.cur == p { break; } } true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _c_term(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me._c_atom()?
                && ({ loop { let p = me.cur; if !({
                let p0 = me.save();
                ((
                    me.eat(&Tok::Star)
                    || me.eat(&Tok::Slash)
                    || me.eat(&Tok::Percent)
                )
                    && (me._c_atom()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }) || me.cur == p { break; } } true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _c_atom(&mut self) -> R {
        let me = self;
        let hit = me.eat_if(matches!(me.peek(), Tok::Int(0..)))
            || ({
                let p0 = me.save();
                (me.eat(&Tok::LParen)
                    && (me._const()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                    && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                ((
                    me.word("min")
                    || me.word("max")
                )
                    && (me.eat(&Tok::LParen) || (me.committed(p0) && me.expected("LParen")?))
                    && (me._const()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                    && ({ loop { let p = me.cur; if !({
                    let p0 = me.save();
                    (me.eat(&Tok::Comma)
                        && (me._const()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                    || { me.back(p0); false }
                }) || me.cur == p { break; } me.laid(Form::After, Group::CAtom, p); } true })
                    && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me._ident()?
                    && ({ let _ = ({
                    let p0 = me.save();
                    (me.eat(&Tok::Dot)
                        && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                    || { me.back(p0); false }
                }); true }))
                || { me.back(p0); false }
            });
        Ok(hit)
    }

    fn _fn_type(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Fn)
                && (me.eat(&Tok::LParen) || (me.committed(p0) && me.expected("LParen")?))
                && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !me._type()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::FnType, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::FnType, from); true }) || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?))
                && ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::Arrow)
                    && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _dotted_type(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((matches!(me.peek(), Tok::Ident(_)) && matches!(me.ahead(1), Tok::Dot))
                && (me.eat_if(matches!(me.peek(), Tok::Ident(_))) || (me.committed(p0) && me.expected("\"_\"")?))
                && ((({
                let p0 = me.save();
                (me.eat(&Tok::Dot)
                    && (me._member()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }) && ({ loop { let p = me.cur; if !({
                let p0 = me.save();
                (me.eat(&Tok::Dot)
                    && (me._member()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }) || me.cur == p { break; } } true })) || (me.committed(p0) && me.expected("Dot")?))
                && ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::Lt)
                    && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::Gt) { break; } if !me._type_arg()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::DottedType, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::DottedType, from); true }) || (me.committed(p0) && me.expected("\"\"")?))
                    && (me._close()? || (me.committed(p0) && me.expected("Gt")?)))
                || { me.back(p0); false }
            }); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _named_type(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me._type_name()?
                && ({ let _ = (
                me.flags.scoped
                || ({
                    let p0 = me.save();
                    (me.eat(&Tok::Lt)
                        && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::Gt) { break; } if !me._type_arg()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::NamedType, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::NamedType, from); true }) || (me.committed(p0) && me.expected("\"\"")?))
                        && (me._close()? || (me.committed(p0) && me.expected("Gt")?)))
                    || { me.back(p0); false }
                })
            ); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _type_name(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = me._ident()?;
        if hit {
            me.closed(Hook::TypeName, open, start)?;
        }
        Ok(hit)
    }

    fn _record_type(&mut self) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                (me.flags.collect
                    && (({ let old = std::mem::replace(&mut me.flags.collect, false); let hit = ({ let old = std::mem::replace(&mut me.flags.named, true); let hit = me._record_body()?; me.flags.named = old; hit }); me.flags.collect = old; hit }) || (me.committed(p0) && me.expected("LBrace")?)))
                || { me.back(p0); false }
            })
            || ({ let old = std::mem::replace(&mut me.flags.named, false); let hit = me._record_body()?; me.flags.named = old; hit });
        Ok(hit)
    }

    fn _record_body(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::LBrace)
                && ((
                me._alone()?
                || ({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RBrace) { break; } if !me._field()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::RecordBody, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::RecordBody, from); true })
            ) || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _field(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (({ let _ = (
                ({
                    let p0 = me.save();
                    (me.flags.named
                        && ({ loop { let p = me.cur; if !me.eat_if(matches!(me.peek(), Tok::Doc(_))) || me.cur == p { break; } } true })
                        && ({ loop { let p = me.cur; if !me._annotation()? || me.cur == p { break; } } true }))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (matches!(me.peek(), Tok::At)
                        && (me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationAnonymous))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(AnnotationAnonymous))?)))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (matches!(me.peek(), Tok::Doc(_))
                        && (me.refuse((me.here().0, me.here().1), |me| rule!(DocAnonymous))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(DocAnonymous))?)))
                    || { me.back(p0); false }
                })
            ); true })
                && ({ let _ = ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Export) && matches!(me.ahead(1), t if t.is_word()))
                    && (me.eat(&Tok::Export) || (me.committed(p0) && me.expected("Export")?)))
                || { me.back(p0); false }
            }); true })
                && (me._field_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?))
                && ((
                ({
                    let p0 = me.save();
                    (({ let from = me.cur; me.word("lazy") && ({ let l_l = Capture { from, to: me.cur };
                        ((
                        me.flags.named
                        || me.refuse((me.line_of(l_l), me.col_of(l_l)), |me| rule!(LazyAnonymous))?
                    ) || (me.committed(p0) && me.refuse((me.line_of(l_l), me.col_of(l_l)), |me| rule!(LazyAnonymous))?))
                        && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                        && ({ let _ = ({
                        let p0 = me.save();
                        (({ let from = me.cur; me.eat(&Tok::Where) && ({ let l_w = Capture { from, to: me.cur };
                            ({ let _ = me._rule_name()?; true })
                            && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                            && ({ loop { let p = me.cur; if !({
                            let p0 = me.save();
                            (me.eat(&Tok::Where)
                                && ({ let _ = me._rule_name()?; true })
                                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
                            || { me.back(p0); false }
                        }) || me.cur == p { break; } } true })
                            && ((
                            me.flags.named
                            || me.refuse((me.line_of(l_w), me.col_of(l_w)), |me| rule!(WhereAnonymous))?
                        ) || (me.committed(p0) && me.refuse((me.line_of(l_w), me.col_of(l_w)), |me| rule!(WhereAnonymous))?))
                            && (me.refuse((me.line_of(l_w), me.col_of(l_w)), |me| rule!(LazyWhere))? || (me.committed(p0) && me.refuse((me.line_of(l_w), me.col_of(l_w)), |me| rule!(LazyWhere))?)) }) }))
                        || { me.back(p0); false }
                    }); true }) }) }))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (me._type()?
                        && ({ let _ = ({
                        let p0 = me.save();
                        (({ let from = me.cur; me.eat(&Tok::Where) && ({ let l_w = Capture { from, to: me.cur };
                            ({ let _ = me._rule_name()?; true })
                            && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                            && ({ loop { let p = me.cur; if !({
                            let p0 = me.save();
                            (me.eat(&Tok::Where)
                                && ({ let _ = me._rule_name()?; true })
                                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
                            || { me.back(p0); false }
                        }) || me.cur == p { break; } } true })
                            && ((
                            me.flags.named
                            || me.refuse((me.line_of(l_w), me.col_of(l_w)), |me| rule!(WhereAnonymous))?
                        ) || (me.committed(p0) && me.refuse((me.line_of(l_w), me.col_of(l_w)), |me| rule!(WhereAnonymous))?)) }) }))
                        || { me.back(p0); false }
                    }); true }))
                    || { me.back(p0); false }
                })
            ) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::Field, open, start)?;
        }
        Ok(hit)
    }

    pub(super) fn _block(&mut self) -> R {
        let me = self;
        if me.depth >= 1024 {
            return me.refuse((me.here().0, me.here().1), |me| rule!(NestingTooDeep, max = "1024"));
        }
        me.depth += 1;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::LBrace)
                && (me.many_recovering(
                    Group::Block,
                    |me| (matches!(me.peek(), Tok::RBrace) || matches!(me.peek(), Tok::Eof)),
                    |me| Ok(me._b_item()?),
                    |me| me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found())),
                    None::<fn(&mut Self) -> R>,
                )? || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?)))
            || { me.back(p0); false }
        });
        me.depth -= 1;
        Ok(hit)
    }

    fn _b_item(&mut self) -> R {
        let me = self;
        let hit = me.eat_if(matches!(me.peek(), Tok::Doc(_)))
            || me.eat(&Tok::Semi)
            || ({
                let p0 = me.save();
                (me.flags.quote
                    && ((matches!(me.peek(), Tok::Ident(w) if w == "\0") && !me.no_newline_at(1) && (matches!(me.ahead(1), Tok::LParen) || matches!(me.ahead(1), Tok::LBracket))) || (me.committed(p0) && me.expected("\"\\0\"")?))
                    && ((
                    me.attempt(|me| Ok(me._stmt()?))
                    || me.splice()
                ) || (me.committed(p0) && me.expected("\"\\0\"")?)))
                || { me.back(p0); false }
            })
            || me._stmt()?;
        Ok(hit)
    }

    pub(super) fn _stmt(&mut self) -> R {
        let me = self;
        let hit = me._let()?
            || me._return()?
            || me._break()?
            || me._continue()?
            || me._if()?
            || me._while()?
            || me._for()?
            || me._parallel()?
            || me._region()?
            || me._drop()?
            || me._assign()?
            || me._expr_stmt()?;
        Ok(hit)
    }

    fn _let(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (({ let from = me.cur; me.eat(&Tok::Let) && ({ let l_l = Capture { from, to: me.cur };
                ((
                ({
                    let p0 = me.save();
                    ((matches!(me.peek(), Tok::Mut) && matches!(me.ahead(1), Tok::Ident(_)) && (matches!(me.ahead(2), Tok::LParen) || matches!(me.ahead(2), Tok::LBrace)))
                        && (me.eat(&Tok::Mut) || (me.committed(p0) && me.expected("Mut")?))
                        && ({ let from = me.cur; (me.eat_if(matches!(me.peek(), Tok::Ident(_))) || (me.committed(p0) && me.expected("\"_\"")?)) && ({ let l_v = Capture { from, to: me.cur };
                        (me.refuse((me.line_of(l_l), me.col_of(l_v)), |me| rule!(LetMutPattern, variant = me.text(l_v)))? || (me.committed(p0) && me.refuse((me.line_of(l_l), me.col_of(l_v)), |me| rule!(LetMutPattern, variant = me.text(l_v)))?)) }) }))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    ((matches!(me.peek(), Tok::Mut) && matches!(me.ahead(1), Tok::LParen))
                        && (me.eat(&Tok::Mut) || (me.committed(p0) && me.expected("Mut")?))
                        && ({ let from = me.cur; (me.eat(&Tok::LParen) || (me.committed(p0) && me.expected("LParen")?)) && ({ let l_p = Capture { from, to: me.cur };
                        (me.refuse((me.line_of(l_l), me.col_of(l_p)), |me| rule!(LetMutTuple))? || (me.committed(p0) && me.refuse((me.line_of(l_l), me.col_of(l_p)), |me| rule!(LetMutTuple))?)) }) }))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (me.look(|me| Ok((
                        me.eat(&Tok::LParen)
                        || ({
                            let p0 = me.save();
                            (me.eat_if(matches!(me.peek(), Tok::Ident(_)))
                                && ({ loop { let p = me.cur; if !({
                                let p0 = me.save();
                                (me.eat(&Tok::Dot)
                                    && (me.eat_if(matches!(me.peek(), Tok::Ident(_))) || (me.committed(p0) && me.expected("\"_\"")?)))
                                || { me.back(p0); false }
                            }) || me.cur == p { break; } } true })
                                && ((
                                me.eat(&Tok::LParen)
                                || me.eat(&Tok::LBrace)
                            ) || (me.committed(p0) && me.expected("LBrace")?)))
                            || { me.back(p0); false }
                        })
                    )))
                        && (me._ref_let()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (({ let _ = me.eat(&Tok::Mut); true })
                        && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                        && ({ let _ = ({
                        let p0 = me.save();
                        (me.eat(&Tok::Colon)
                            && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                            && ({ let _ = me._rules()?; true }))
                        || { me.back(p0); false }
                    }); true })
                        && (me.eat(&Tok::Eq) || (me.committed(p0) && me.expected("Eq")?))
                        && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                        && ({ let _ = me.eat(&Tok::Semi); true }))
                    || { me.back(p0); false }
                })
            ) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)) }) }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _ref_let(&mut self) -> R {
        let me = self;
        let open = me.open(Kind::RefLet);
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me._pattern()?
                && (me.eat(&Tok::Eq) || (me.committed(p0) && me.expected("Eq")?))
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::Else)
                    && (me._block()? || (me.committed(p0) && me.expected("LBrace")?)))
                || { me.back(p0); false }
            }); true })
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        me.close(open, hit);
        if hit {
            me.closed(Hook::RefLet, open, start)?;
        }
        Ok(hit)
    }

    fn _return(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Return)
                && ((
                (matches!(me.peek(), Tok::Semi) || matches!(me.peek(), Tok::RBrace) || matches!(me.peek(), Tok::Eof))
                || me._expr()?
            ) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _break(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Break)
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _continue(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Continue)
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _if(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::If)
                && ((
                ({
                    let p0 = me.save();
                    (me.eat(&Tok::Let)
                        && (me._pattern()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                        && (me.eat(&Tok::Eq) || (me.committed(p0) && me.expected("Eq")?))
                        && (({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._expr()?; me.flags.nostruct = old; hit }) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                        && (me._block()? || (me.committed(p0) && me.expected("LBrace")?))
                        && ({ let _ = me._else()?; true }))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._expr()?; me.flags.nostruct = old; hit })
                        && (me._block()? || (me.committed(p0) && me.expected("LBrace")?))
                        && ({ let _ = me._else()?; true }))
                    || { me.back(p0); false }
                })
            ) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _else(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Else)
                && ((
                ({
                    let p0 = me.save();
                    (me.eat(&Tok::If)
                        && ((
                        ({
                            let p0 = me.save();
                            (me.eat(&Tok::Let)
                                && (me._pattern()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                                && (me.eat(&Tok::Eq) || (me.committed(p0) && me.expected("Eq")?))
                                && (({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._expr()?; me.flags.nostruct = old; hit }) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                                && (me._block()? || (me.committed(p0) && me.expected("LBrace")?))
                                && ({ let _ = me._else()?; true }))
                            || { me.back(p0); false }
                        })
                        || ({
                            let p0 = me.save();
                            (({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._expr()?; me.flags.nostruct = old; hit })
                                && (me._block()? || (me.committed(p0) && me.expected("LBrace")?))
                                && ({ let _ = me._else()?; true }))
                            || { me.back(p0); false }
                        })
                    ) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
                    || { me.back(p0); false }
                })
                || me._block()?
            ) || (me.committed(p0) && me.expected("LBrace")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _while(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::While)
                && ((
                ({
                    let p0 = me.save();
                    (me.eat(&Tok::Let)
                        && (me._pattern()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                        && (me.eat(&Tok::Eq) || (me.committed(p0) && me.expected("Eq")?))
                        && (({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._expr()?; me.flags.nostruct = old; hit }) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                        && (me._block()? || (me.committed(p0) && me.expected("LBrace")?)))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = ({
                        let p0 = me.save();
                        (me._expr()?
                            && ({ let _ = me._rules()?; true })
                            && ({ let _ = me._measure()?; true }))
                        || { me.back(p0); false }
                    }); me.flags.nostruct = old; hit })
                        && (me._block()? || (me.committed(p0) && me.expected("LBrace")?)))
                    || { me.back(p0); false }
                })
            ) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _for(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (({ let _ = ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Ident(w) if w == "await") && matches!(me.ahead(1), Tok::For))
                    && (me.word("await") || (me.committed(p0) && me.expected("\"await\"")?)))
                || { me.back(p0); false }
            }); true })
                && (me.eat(&Tok::For) || (me.committed(p0) && me.expected("For")?))
                && (me._binding()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me.eat(&Tok::In) || (me.committed(p0) && me.expected("In")?))
                && ((
                ({
                    let p0 = me.save();
                    ((matches!(me.peek(), Tok::Ident(w) if w == "consume") && matches!(me.ahead(1), Tok::Ident(_)))
                        && (me.word("consume") || (me.committed(p0) && me.expected("\"consume\"")?))
                        && (({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._expr()?; me.flags.nostruct = old; hit }) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
                    || { me.back(p0); false }
                })
                || ({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = ({
                    let p0 = me.save();
                    (me._expr()?
                        && ({ let _ = ({
                        let p0 = me.save();
                        (me.eat(&Tok::DotDot)
                            && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
                        || { me.back(p0); false }
                    }); true }))
                    || { me.back(p0); false }
                }); me.flags.nostruct = old; hit })
            ) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && (me._block()? || (me.committed(p0) && me.expected("LBrace")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _parallel(&mut self) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Ident(w) if w == "parallel") && matches!(me.ahead(1), Tok::Ident(_)) && matches!(me.ahead(2), Tok::In))
                    && (me.word("parallel") || (me.committed(p0) && me.expected("\"parallel\"")?))
                    && (me._lanes()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Ident(w) if w == "await") && matches!(me.ahead(1), Tok::Ident(w) if w == "parallel") && matches!(me.ahead(2), Tok::Ident(_)) && matches!(me.ahead(3), Tok::In))
                    && (me.word("await") || (me.committed(p0) && me.expected("\"await\"")?))
                    && (me.word("parallel") || (me.committed(p0) && me.expected("\"parallel\"")?))
                    && (me._lanes()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            });
        Ok(hit)
    }

    fn _lanes(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me._ident()?
                && (me.eat(&Tok::In) || (me.committed(p0) && me.expected("In")?))
                && (({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._expr()?; me.flags.nostruct = old; hit }) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && (me._block()? || (me.committed(p0) && me.expected("LBrace")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _binding(&mut self) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                (me.look(|me| Ok((
                    me.eat(&Tok::LParen)
                    || ({
                        let p0 = me.save();
                        (me.eat_if(matches!(me.peek(), Tok::Ident(_)))
                            && ({ loop { let p = me.cur; if !({
                            let p0 = me.save();
                            (me.eat(&Tok::Dot)
                                && (me.eat_if(matches!(me.peek(), Tok::Ident(_))) || (me.committed(p0) && me.expected("\"_\"")?)))
                            || { me.back(p0); false }
                        }) || me.cur == p { break; } } true })
                            && (me.eat(&Tok::LBrace) || (me.committed(p0) && me.expected("LBrace")?)))
                        || { me.back(p0); false }
                    })
                )))
                    && (me._pat_atom()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            })
            || me._ident()?;
        Ok(hit)
    }

    fn _region(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Region)
                && ((
                ({
                    let p0 = me.save();
                    (me.eat(&Tok::In)
                        && (({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._expr()?; me.flags.nostruct = old; hit }) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                        && (me._block()? || (me.committed(p0) && me.expected("LBrace")?))
                        && ({ let _ = ({
                        let p0 = me.save();
                        (me.eat(&Tok::Else)
                            && (me._block()? || (me.committed(p0) && me.expected("LBrace")?)))
                        || { me.back(p0); false }
                    }); true }))
                    || { me.back(p0); false }
                })
                || me._block()?
            ) || (me.committed(p0) && me.expected("LBrace")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _drop(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Drop)
                && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _assign(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.look(|me| Ok(({
                let p0 = me.save();
                ((
                    me.eat_if(matches!(me.peek(), Tok::Ident(_)))
                    || me.eat(&Tok::Vself)
                )
                    && (me._store()? || (me.committed(p0) && me.expected("ShrEq")?)))
                || { me.back(p0); false }
            })))
                && ((
                me._ident()?
                || me.eat(&Tok::Vself)
            ) || (me.committed(p0) && me.expected("Vself")?))
                && (me._store()? || (me.committed(p0) && me.expected("ShrEq")?))
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && ({ let _ = me.eat(&Tok::Semi); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _store(&mut self) -> R {
        let me = self;
        let hit = me.eat(&Tok::Eq)
            || me.eat(&Tok::PlusEq)
            || me.eat(&Tok::MinusEq)
            || me.eat(&Tok::StarEq)
            || me.eat(&Tok::SlashEq)
            || me.eat(&Tok::PercentEq)
            || me.eat(&Tok::AmpEq)
            || me.eat(&Tok::PipeEq)
            || me.eat(&Tok::CaretEq)
            || me.eat(&Tok::ShlEq)
            || me.eat(&Tok::ShrEq);
        Ok(hit)
    }

    fn _expr_stmt(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me._stmt_expr()?
                && ((
                ({
                    let p0 = me.save();
                    (me.flags.place
                        && (me._store()? || (me.committed(p0) && me.expected("ShrEq")?))
                        && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                        && ({ let _ = me.eat(&Tok::Semi); true }))
                    || { me.back(p0); false }
                })
                || me._plain_stmt()?
            ) || (me.committed(p0) && me.expected("\"\"")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _plain_stmt(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({ let _ = me.eat(&Tok::Semi); true });
        if hit {
            me.closed(Hook::PlainStmt, open, start)?;
        }
        Ok(hit)
    }

    fn _stmt_expr(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = me._expr()?;
        if hit {
            me.closed(Hook::StmtExpr, open, start)?;
        }
        Ok(hit)
    }

    pub(super) fn _expr(&mut self) -> R {
        self._expr_from(0)
    }

    fn _expr_from(&mut self, min: usize) -> R {
        let me = self;
        let open = me.open(Kind::Expr);
        if !me._unary()? {
            me.close(open, false);
            return Ok(false);
        }
        while let Some((level, right)) = Self::_expr_level(me.peek()) {
            if level < min {
                break;
            }
            me.take();
            if !me._expr_from(if right { level } else { level + 1 })? {
                me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?;
            }
        }
        me.close(open, true);
        Ok(true)
    }

    /// The level of a binary operator, loosest first, and whether it groups to
    /// the right.
    pub(super) fn _expr_level(tok: &Tok) -> Option<(usize, bool)> {
        Some(match tok {
            Tok::Implies => (0, true),
            Tok::OrOr => (1, false),
            Tok::AndAnd => (2, false),
            Tok::EqEq => (3, false),
            Tok::NotEq => (3, false),
            Tok::TildeMatch => (3, false),
            Tok::Lt => (4, false),
            Tok::LtEq => (4, false),
            Tok::Gt => (4, false),
            Tok::GtEq => (4, false),
            Tok::QuestionQuestion => (5, true),
            Tok::Pipe => (6, false),
            Tok::Caret => (7, false),
            Tok::Amp => (8, false),
            Tok::Shl => (9, false),
            Tok::Shr => (9, false),
            Tok::Plus => (10, false),
            Tok::Minus => (10, false),
            Tok::Star => (11, false),
            Tok::Slash => (11, false),
            Tok::Percent => (11, false),
            _ => return None,
        })
    }

    fn _unary(&mut self) -> R {
        let me = self;
        if me.depth >= 1024 {
            return me.refuse((me.here().0, me.here().1), |me| rule!(NestingTooDeep, max = "1024"));
        }
        me.depth += 1;
        let hit = ({
                let p0 = me.save();
                (me.eat(&Tok::Minus)
                    && (me._unary()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.eat(&Tok::Bang)
                    && (me._unary()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.eat(&Tok::Tilde)
                    && (me._unary()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Ident(w) if w == "consume") && (matches!(me.ahead(1), Tok::Ident(_)) || matches!(me.ahead(1), Tok::Vself)))
                    && (me.word("consume") || (me.committed(p0) && me.expected("\"consume\"")?))
                    && (me._postfix()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Ident(w) if w == "await") && (matches!(me.ahead(1), Tok::Ident(_)) || matches!(me.ahead(1), Tok::Vself)))
                    && (me._await_tail()? || (me.committed(p0) && me.expected("\"await\"")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Ident(w) if w == "fork") && (matches!(me.ahead(1), Tok::Ident(_)) || matches!(me.ahead(1), Tok::Vself)))
                    && (me._fork_tail()? || (me.committed(p0) && me.expected("\"fork\"")?)))
                || { me.back(p0); false }
            })
            || me._postfix()?;
        me.depth -= 1;
        Ok(hit)
    }

    fn _await_tail(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.word("await")
                && (me._postfix()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::AwaitTail, open, start)?;
        }
        Ok(hit)
    }

    fn _fork_tail(&mut self) -> R {
        let me = self;
        let open = me.mark();
        let start = me.cur;
        let hit = ({
            let p0 = me.save();
            (me.word("fork")
                && (me._postfix()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        });
        if hit {
            me.closed(Hook::ForkTail, open, start)?;
        }
        Ok(hit)
    }

    fn _postfix(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (({ let from = me.cur; ({
                let p0 = me.save();
                (me._primary()?
                    && (({ let mut links = 0u32; loop { if me.look(|me| Ok(!me.look(|me| Ok((
                        me.eat(&Tok::Question)
                        || me.eat(&Tok::Dot)
                        || me.eat(&Tok::LBracket)
                        || (matches!(me.peek(), Tok::ColonColon) && matches!(me.ahead(1), Tok::Ident(_)) && matches!(me.ahead(2), Tok::Dot) && matches!(me.ahead(3), Tok::Ident(_)) && matches!(me.ahead(4), Tok::LParen))
                    ))))) { break; } links += 1; if me.depth.saturating_add(links) >= 1024 { me.refuse((me.here().0, me.here().1), |me| rule!(NestingTooDeep, max = "1024"))?; } let p = me.cur; if !me._link()? { me.expected("ColonColon")?; } if me.cur == p { break; } me.laid(Form::Link, Group::Postfix, p); } true }) || (me.committed(p0) && me.expected("\"\"")?)))
                || { me.back(p0); false }
            }) && ({ let l_r = Capture { from, to: me.cur };
                ({ let _ = ({
                let p0 = me.save();
                (({ let from = me.cur; me.eat(&Tok::ColonColon) && ({ let l_c = Capture { from, to: me.cur };
                    ({ let from = me.cur; (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)) && ({ let l_p = Capture { from, to: me.cur };
                    (me.refuse((me.line_of(l_c), me.col_of(l_c)), |me| rule!(ProtocolCallNoValue, receiver = me.text(l_r), protocol = me.text(l_p)))? || (me.committed(p0) && me.refuse((me.line_of(l_c), me.col_of(l_c)), |me| rule!(ProtocolCallNoValue, receiver = me.text(l_r), protocol = me.text(l_p)))?)) }) }) }) }))
                || { me.back(p0); false }
            }); true }) }) }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _link(&mut self) -> R {
        let me = self;
        let hit = me.eat(&Tok::Question)
            || ({
                let p0 = me.save();
                (me.eat(&Tok::Dot)
                    && ((
                    me.eat_if(matches!(me.peek(), Tok::Int(0..)))
                    || ({
                        let p0 = me.save();
                        (me._member()?
                            && ({ let _ = ({
                            let p0 = me.save();
                            (matches!(me.peek(), Tok::Lt)
                                && (me.attempt(|me| Ok(({
                                let p0 = me.save();
                                (me._type_args()?
                                    && (matches!(me.peek(), Tok::LParen) || (me.committed(p0) && me.expected("LParen")?)))
                                || { me.back(p0); false }
                            }))) || (me.committed(p0) && me.expected("Lt")?)))
                            || { me.back(p0); false }
                        }); true })
                            && ({ let _ = me._args()?; true }))
                        || { me.back(p0); false }
                    })
                ) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.eat(&Tok::LBracket)
                    && (({ let old = std::mem::replace(&mut me.flags.nostruct, false); let hit = me._expr()?; me.flags.nostruct = old; hit }) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                    && (me.eat(&Tok::RBracket) || (me.committed(p0) && me.expected("RBracket")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.eat(&Tok::ColonColon)
                    && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                    && (me.eat(&Tok::Dot) || (me.committed(p0) && me.expected("Dot")?))
                    && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                    && (me._args()? || (me.committed(p0) && me.expected("LParen")?)))
                || { me.back(p0); false }
            });
        Ok(hit)
    }

    fn _args(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::LParen)
                && (({ let old = std::mem::replace(&mut me.flags.nostruct, false); let hit = ({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !me._arg()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?; } me.laid(Form::Element, Group::Args, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::Args, from); true }); me.flags.nostruct = old; hit }) || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _arg(&mut self) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Ident(_)) && matches!(me.ahead(1), Tok::Colon))
                    && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                    && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?))
                    && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                    && ({ let _ = ({
                    let p0 = me.save();
                    (me.look(|me| Ok(({
                        let p0 = me.save();
                        (me.eat(&Tok::Comma)
                            && (!me.look(|me| Ok((
                            ({
                                let p0 = me.save();
                                (me.eat_if(matches!(me.peek(), Tok::Ident(_)))
                                    && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?)))
                                || { me.back(p0); false }
                            })
                            || me.eat(&Tok::RParen)
                        ))) || (me.committed(p0) && me.expected("\"\"")?)))
                        || { me.back(p0); false }
                    })))
                        && (me.eat(&Tok::Comma) || (me.committed(p0) && me.expected("Comma")?))
                        && (me.refuse((me.here().0, me.here().1), |me| rule!(ArgBeforeNamed))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ArgBeforeNamed))?)))
                    || { me.back(p0); false }
                }); true }))
                || { me.back(p0); false }
            })
            || me._expr()?;
        Ok(hit)
    }

    fn _values(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::LParen)
                && (({ let old = std::mem::replace(&mut me.flags.nostruct, false); let hit = ({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !me._value()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?; } me.laid(Form::Element, Group::Values, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::Values, from); true }); me.flags.nostruct = old; hit }) || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _value(&mut self) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Ident(_)) && matches!(me.ahead(1), Tok::Colon))
                    && (me.refuse((me.here().0, me.here().1), |me| rule!(ArgNameHere))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ArgNameHere))?)))
                || { me.back(p0); false }
            })
            || me._expr()?;
        Ok(hit)
    }

    fn _primary(&mut self) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Ident(_)) && matches!(me.ahead(1), Tok::Arrow))
                    && (me._lambda()? || (me.committed(p0) && me.expected("LParen")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (!me.flags.nostruct
                    && ((matches!(me.peek(), Tok::Ident(_)) && matches!(me.ahead(1), Tok::Dot) && matches!(me.ahead(2), Tok::Ident(_)) && matches!(me.ahead(3), Tok::LBrace)) || (me.committed(p0) && me.expected("\"_\"")?))
                    && (me._ns_struct()? || (me.committed(p0) && me.expected("LParen")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Ident(_)) && me.no_newline_at(1) && matches!(me.ahead(1), Tok::Str(_) | Tok::TemplateStr { .. }))
                    && ((
                    ({
                        let p0 = me.save();
                        (me.word("vyrn")
                            && (me.string(true)? || (me.committed(p0) && me.expected("\"\\\"\"")?)))
                        || { me.back(p0); false }
                    })
                    || me._tagged()?
                ) || (me.committed(p0) && me.expected("\"_\"")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Ident(w) if w == "forall") && matches!(me.ahead(1), Tok::Ident(_)) && matches!(me.ahead(2), Tok::Colon))
                    && (me._forall()? || (me.committed(p0) && me.expected("\"forall\"")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (((matches!(me.peek(), Tok::Ident(w) if w == "all") || matches!(me.peek(), Tok::Ident(w) if w == "any")) && matches!(me.ahead(1), Tok::LParen) && matches!(me.ahead(2), Tok::Ident(_)) && matches!(me.ahead(3), Tok::In))
                    && (me._bounded()? || (me.committed(p0) && me.expected("\"any\"")?)))
                || { me.back(p0); false }
            })
            || me._ident_expr()?
            || me.eat_if(matches!(me.peek(), Tok::Int(_) | Tok::Float(_)))
            || me.eat_if(matches!(me.peek(), Tok::Byte(_)))
            || me.string(false)?
            || me.eat(&Tok::True)
            || me.eat(&Tok::False)
            || me._array_lit()?
            || me._match()?
            || me._if_expr()?
            || ({
                let p0 = me.save();
                (matches!(me.peek(), Tok::LParen)
                    && (me.look(|me| Ok(me._lambda_head()?)) || (me.committed(p0) && me.expected("LParen")?))
                    && (me._lambda()? || (me.committed(p0) && me.expected("LParen")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (matches!(me.peek(), Tok::OrOr)
                    && (me.refuse((me.here().0, me.here().1), |me| rule!(LambdaNotHere, form = "||", fix = "`() -> ...`"))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(LambdaNotHere, form = "||", fix = "`() -> ...`"))?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (matches!(me.peek(), Tok::Pipe)
                    && (me.refuse((me.here().0, me.here().1), |me| rule!(LambdaNotHere, form = "|x|", fix = "`x -> ...`, or `(x, y) -> ...` for more than one"))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(LambdaNotHere, form = "|x|", fix = "`x -> ...`, or `(x, y) -> ...` for more than one"))?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (!me.flags.nostruct
                    && ((matches!(me.peek(), Tok::Vself) && matches!(me.ahead(1), Tok::Dot) && matches!(me.ahead(2), Tok::Ident(_)) && matches!(me.ahead(3), Tok::LBrace)) || (me.committed(p0) && me.expected("Vself")?))
                    && (me._ns_struct()? || (me.committed(p0) && me.expected("LParen")?)))
                || { me.back(p0); false }
            })
            || me.eat(&Tok::Vself)
            || ({
                let p0 = me.save();
                (!me.flags.nostruct
                    && (matches!(me.peek(), Tok::LParen) || (me.committed(p0) && me.expected("LParen")?))
                    && (me.look(|me| Ok(({
                    let p0 = me.save();
                    (me._var_head()?
                        && (me.eat(&Tok::Dot) || (me.committed(p0) && me.expected("Dot")?))
                        && (me.eat_if(matches!(me.peek(), Tok::Ident(_))) || (me.committed(p0) && me.expected("\"_\"")?))
                        && (me.eat(&Tok::LBrace) || (me.committed(p0) && me.expected("LBrace")?)))
                    || { me.back(p0); false }
                }))) || (me.committed(p0) && me.expected("LParen")?))
                    && (me._ns_struct()? || (me.committed(p0) && me.expected("LParen")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.eat(&Tok::LParen)
                    && (({ let old = std::mem::replace(&mut me.flags.nostruct, false); let hit = ({
                    let p0 = me.save();
                    (me._expr()?
                        && ({ loop { let p = me.cur; if !({
                        let p0 = me.save();
                        (me.eat(&Tok::Comma)
                            && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
                        || { me.back(p0); false }
                    }) || me.cur == p { break; } me.laid(Form::After, Group::Primary, p); } true }))
                    || { me.back(p0); false }
                }); me.flags.nostruct = old; hit }) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                    && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
                || { me.back(p0); false }
            });
        Ok(hit)
    }

    fn _forall(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.word("forall")
                && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?))
                && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me.eat(&Tok::Comma) || (me.committed(p0) && me.expected("Comma")?))
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _bounded(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            ((
                me.word("all")
                || me.word("any")
            )
                && (me.eat(&Tok::LParen) || (me.committed(p0) && me.expected("LParen")?))
                && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && (me.eat(&Tok::In) || (me.committed(p0) && me.expected("In")?))
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && (me.eat(&Tok::DotDot) || (me.committed(p0) && me.expected("DotDot")?))
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && (me.eat(&Tok::Comma) || (me.committed(p0) && me.expected("Comma")?))
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _ns_struct(&mut self) -> R {
        let me = self;
        let open = me.open(Kind::NsStruct);
        let hit = ({
            let p0 = me.save();
            (me._var_head()?
                && (me.eat(&Tok::Dot) || (me.committed(p0) && me.expected("Dot")?))
                && (me.eat_if(matches!(me.peek(), Tok::Ident(_))) || (me.committed(p0) && me.expected("\"_\"")?))
                && (me._struct_body()? || (me.committed(p0) && me.expected("LBrace")?)))
            || { me.back(p0); false }
        });
        me.close(open, hit);
        Ok(hit)
    }

    fn _var_head(&mut self) -> R {
        let me = self;
        let hit = me.eat_if(matches!(me.peek(), Tok::Ident(_)))
            || me.eat(&Tok::Vself)
            || ({
                let p0 = me.save();
                (me.eat(&Tok::LParen)
                    && (me._var_head()? || (me.committed(p0) && me.expected("LParen")?))
                    && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
                || { me.back(p0); false }
            });
        Ok(hit)
    }

    fn _tagged(&mut self) -> R {
        let me = self;
        let open = me.open(Kind::Tagged);
        let hit = ({
            let p0 = me.save();
            (me.eat_if(matches!(me.peek(), Tok::Ident(_)))
                && (me.string(true)? || (me.committed(p0) && me.expected("\"\\\"\"")?)))
            || { me.back(p0); false }
        });
        me.close(open, hit);
        Ok(hit)
    }

    fn _ident_expr(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat_if(matches!(me.peek(), Tok::Ident(_)))
                && ({ loop { let p = me.cur; if !({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Dot) && matches!(me.ahead(1), Tok::Ident(_)) && matches!(me.ahead(2), Tok::Question) && matches!(me.ahead(3), Tok::LParen))
                    && (me._folded()? || (me.committed(p0) && me.expected("Dot")?)))
                || { me.back(p0); false }
            }) || me.cur == p { break; } } true })
                && ({ let _ = ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::Question) && matches!(me.ahead(1), Tok::LParen))
                    && (me._fallible()? || (me.committed(p0) && me.expected("Question")?)))
                || { me.back(p0); false }
            }); true })
                && ({ let _ = ({
                let p0 = me.save();
                (matches!(me.peek(), Tok::Lt)
                    && (me.attempt(|me| Ok(({
                    let p0 = me.save();
                    (me._type_args()?
                        && ({ let _ = (
                        ({
                            let p0 = me.save();
                            ((matches!(me.peek(), Tok::Dot) && matches!(me.ahead(1), Tok::Ident(_)) && matches!(me.ahead(2), Tok::LParen))
                                && (me._folded()? || (me.committed(p0) && me.expected("Dot")?)))
                            || { me.back(p0); false }
                        })
                        || ({
                            let p0 = me.save();
                            ((matches!(me.peek(), Tok::Question) && matches!(me.ahead(1), Tok::LParen))
                                && (me._fallible()? || (me.committed(p0) && me.expected("Question")?)))
                            || { me.back(p0); false }
                        })
                    ); true })
                        && (matches!(me.peek(), Tok::LParen) || (me.committed(p0) && me.expected("LParen")?)))
                    || { me.back(p0); false }
                }))) || (me.committed(p0) && me.expected("Lt")?)))
                || { me.back(p0); false }
            }); true })
                && ((
                me._args()?
                || ({
                    let p0 = me.save();
                    (!me.flags.nostruct
                        && (me._struct_body()? || (me.committed(p0) && me.expected("LBrace")?)))
                    || { me.back(p0); false }
                })
                || true
            ) || (me.committed(p0) && me.expected("\"\"")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _folded(&mut self) -> R {
        let me = self;
        let open = me.open(Kind::Folded);
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Dot)
                && (me.eat_if(matches!(me.peek(), Tok::Ident(_))) || (me.committed(p0) && me.expected("\"_\"")?)))
            || { me.back(p0); false }
        });
        me.close(open, hit);
        Ok(hit)
    }

    fn _fallible(&mut self) -> R {
        let me = self;
        let open = me.open(Kind::Fallible);
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Question)
                && ({ let _ = ({
                let p0 = me.save();
                ((matches!(me.peek(), Tok::LParen) && matches!(me.ahead(1), Tok::Ident(_)) && matches!(me.ahead(2), Tok::Colon))
                    && (me.eat(&Tok::LParen) || (me.committed(p0) && me.expected("LParen")?))
                    && (me.refuse((me.here().0, me.here().1), |me| rule!(ArgNameHere))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(ArgNameHere))?)))
                || { me.back(p0); false }
            }); true }))
            || { me.back(p0); false }
        });
        me.close(open, hit);
        Ok(hit)
    }

    fn _type_args(&mut self) -> R {
        let me = self;
        let open = me.open(Kind::TypeArgs);
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Lt)
                && (me._type_arg()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                && ({ loop { let p = me.cur; if !({
                let p0 = me.save();
                (me.eat(&Tok::Comma)
                    && (me._type_arg()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }) || me.cur == p { break; } me.laid(Form::After, Group::TypeArgs, p); } true })
                && (me.eat(&Tok::Gt) || (me.committed(p0) && me.expected("Gt")?)))
            || { me.back(p0); false }
        });
        me.close(open, hit);
        Ok(hit)
    }

    fn _struct_body(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::LBrace)
                && (({ let old = std::mem::replace(&mut me.flags.nostruct, false); let hit = (
                me._alone()?
                || ({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RBrace) { break; } if !me._s_field()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::StructBody, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::StructBody, from); true })
            ); me.flags.nostruct = old; hit }) || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _s_field(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me._field_name()?
                && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?))
                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _lambda_head(&mut self) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                (me.eat(&Tok::LParen)
                    && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?))
                    && (me.eat(&Tok::Arrow) || (me.committed(p0) && me.expected("Arrow")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.eat(&Tok::LParen)
                    && (me._head_part()? || (me.committed(p0) && me.expected("\"_\"")?))
                    && ({ loop { let p = me.cur; if !({
                    let p0 = me.save();
                    (me.eat(&Tok::Comma)
                        && (me._head_part()? || (me.committed(p0) && me.expected("\"_\"")?)))
                    || { me.back(p0); false }
                }) || me.cur == p { break; } me.laid(Form::After, Group::LambdaHead, p); } true })
                    && ((
                    me.eat(&Tok::Colon)
                    || ({
                        let p0 = me.save();
                        (me.eat(&Tok::RParen)
                            && (me.eat(&Tok::Arrow) || (me.committed(p0) && me.expected("Arrow")?)))
                        || { me.back(p0); false }
                    })
                ) || (me.committed(p0) && me.expected("RParen")?)))
                || { me.back(p0); false }
            });
        Ok(hit)
    }

    fn _head_part(&mut self) -> R {
        let me = self;
        if me.depth >= 1024 {
            return me.refuse((me.here().0, me.here().1), |me| rule!(NestingTooDeep, max = "1024"));
        }
        me.depth += 1;
        let hit = ({
                let p0 = me.save();
                (me.eat(&Tok::LParen)
                    && (me._head_part()? || (me.committed(p0) && me.expected("\"_\"")?))
                    && ({ loop { let p = me.cur; if !({
                    let p0 = me.save();
                    (me.eat(&Tok::Comma)
                        && (me._head_part()? || (me.committed(p0) && me.expected("\"_\"")?)))
                    || { me.back(p0); false }
                }) || me.cur == p { break; } me.laid(Form::After, Group::HeadPart, p); } true })
                    && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me.eat_if(matches!(me.peek(), Tok::Ident(_)))
                    && ({ let _ = ({
                    let p0 = me.save();
                    (({ loop { let p = me.cur; if !({
                        let p0 = me.save();
                        (me.eat(&Tok::Dot)
                            && (me.eat_if(matches!(me.peek(), Tok::Ident(_))) || (me.committed(p0) && me.expected("\"_\"")?)))
                        || { me.back(p0); false }
                    }) || me.cur == p { break; } } true })
                        && (me.eat(&Tok::LBrace) || (me.committed(p0) && me.expected("LBrace")?))
                        && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RBrace) { break; } if !me._head_field()? { me.expected("\"_\"")?; } me.laid(Form::Element, Group::HeadPart, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::HeadPart, from); true }) || (me.committed(p0) && me.expected("\"\"")?))
                        && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?)))
                    || { me.back(p0); false }
                }); true }))
                || { me.back(p0); false }
            });
        me.depth -= 1;
        Ok(hit)
    }

    fn _head_field(&mut self) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                (me.field_name()
                    && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?))
                    && (me._head_part()? || (me.committed(p0) && me.expected("\"_\"")?)))
                || { me.back(p0); false }
            })
            || me.eat_if(matches!(me.peek(), Tok::Ident(_)));
        Ok(hit)
    }

    fn _lambda(&mut self) -> R {
        let me = self;
        let open = me.open(Kind::Lambda);
        let hit = ({
            let p0 = me.save();
            ((
                me.eat_if(matches!(me.peek(), Tok::Ident(_)))
                || ({
                    let p0 = me.save();
                    (me.eat(&Tok::LParen)
                        && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !me._lambda_param()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::Lambda, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::Lambda, from); true }) || (me.committed(p0) && me.expected("\"\"")?))
                        && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
                    || { me.back(p0); false }
                })
            )
                && (me.eat(&Tok::Arrow) || (me.committed(p0) && me.expected("Arrow")?))
                && ((
                me._block()?
                || ({ let old = std::mem::replace(&mut me.flags.nostruct, false); let hit = me._expr()?; me.flags.nostruct = old; hit })
            ) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        });
        me.close(open, hit);
        Ok(hit)
    }

    fn _lambda_param(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me._binding()?
                && ({ let _ = ({
                let p0 = me.save();
                (me.eat(&Tok::Colon)
                    && (me._type()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }); true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _array_lit(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::LBracket)
                && (({ let old = std::mem::replace(&mut me.flags.nostruct, false); let hit = (
                ({
                    let p0 = me.save();
                    (me.eat(&Tok::Colon)
                        && (me.eat(&Tok::RBracket) || (me.committed(p0) && me.expected("RBracket")?)))
                    || { me.back(p0); false }
                })
                || me.eat(&Tok::RBracket)
                || ({
                    let p0 = me.save();
                    (me._expr()?
                        && ((
                        ({
                            let p0 = me.save();
                            (me.eat(&Tok::Colon)
                                && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                                && ({ loop { let p = me.cur; if !({
                                let p0 = me.save();
                                (me.eat(&Tok::Comma)
                                    && ((
                                    matches!(me.peek(), Tok::RBracket)
                                    || ({
                                        let p0 = me.save();
                                        (me._expr()?
                                            && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?))
                                            && (me._expr()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
                                        || { me.back(p0); false }
                                    })
                                ) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
                                || { me.back(p0); false }
                            }) || me.cur == p { break; } me.laid(Form::After, Group::ArrayLit, p); } true })
                                && (me.eat(&Tok::RBracket) || (me.committed(p0) && me.expected("RBracket")?)))
                            || { me.back(p0); false }
                        })
                        || ({
                            let p0 = me.save();
                            (({ loop { let p = me.cur; if !({
                                let p0 = me.save();
                                (me.eat(&Tok::Comma)
                                    && ((
                                    matches!(me.peek(), Tok::RBracket)
                                    || me._expr()?
                                ) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
                                || { me.back(p0); false }
                            }) || me.cur == p { break; } me.laid(Form::After, Group::ArrayLit, p); } true })
                                && (me.eat(&Tok::RBracket) || (me.committed(p0) && me.expected("RBracket")?)))
                            || { me.back(p0); false }
                        })
                    ) || (me.committed(p0) && me.expected("RBracket")?)))
                    || { me.back(p0); false }
                })
            ); me.flags.nostruct = old; hit }) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _match(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.eat(&Tok::Match)
                && (({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._expr()?; me.flags.nostruct = old; hit }) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && (me.eat(&Tok::LBrace) || (me.committed(p0) && me.expected("LBrace")?))
                && ((
                me._alone()?
                || ({ let from = me.cur; loop { if (matches!(me.peek(), Tok::RBrace) || matches!(me.peek(), Tok::Eof)) { break; } let p = me.cur; if !me._arm()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } if me.cur == p { break; } me.laid(Form::Item, Group::Match, p); } me.laid(Form::Lines, Group::Match, from); true })
            ) || (me.committed(p0) && me.expected("\"\"")?))
                && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _arm(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me._pattern()?
                && (me.eat(&Tok::FatArrow) || (me.committed(p0) && me.expected("FatArrow")?))
                && ((
                ({
                    let p0 = me.save();
                    (me._block()?
                        && ({ let _ = me.eat(&Tok::Comma); true }))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (me._expr()?
                        && ((
                        me.eat(&Tok::Comma)
                        || ({
                            let p0 = me.save();
                            (me.flags.quote
                                && (matches!(me.peek(), Tok::Eof) || (me.committed(p0) && me.expected("\"\"")?)))
                            || { me.back(p0); false }
                        })
                        || matches!(me.peek(), Tok::RBrace)
                    ) || (me.committed(p0) && me.expected("RBrace")?)))
                    || { me.back(p0); false }
                })
            ) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _pattern(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me._pat_atom()?
                && ({ loop { let p = me.cur; if !({
                let p0 = me.save();
                (me.eat(&Tok::Pipe)
                    && (me._pat_atom()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            }) || me.cur == p { break; } } true }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _pat_atom(&mut self) -> R {
        let me = self;
        if me.depth >= 1024 {
            return me.refuse((me.here().0, me.here().1), |me| rule!(NestingTooDeep, max = "1024"));
        }
        me.depth += 1;
        let hit = ({
                let p0 = me.save();
                (me.eat(&Tok::LParen)
                    && (me._pattern()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                    && ({ loop { let p = me.cur; if !({
                    let p0 = me.save();
                    (me.eat(&Tok::Comma)
                        && (me._pattern()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                    || { me.back(p0); false }
                }) || me.cur == p { break; } me.laid(Form::After, Group::PatAtom, p); } true })
                    && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (me._end()?
                    && ({ let _ = ({
                    let p0 = me.save();
                    ((
                        me.eat(&Tok::DotDotEq)
                        || me.eat(&Tok::DotDot)
                    )
                        && ((
                        me._end()?
                        || me.refuse((me.here().0, me.here().1), |me| rule!(PatRangeEnd, found = me.found()))?
                    ) || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(PatRangeEnd, found = me.found()))?)))
                    || { me.back(p0); false }
                }); true }))
                || { me.back(p0); false }
            })
            || me._literal()?
            || ({
                let p0 = me.save();
                (me._ident()?
                    && ({ loop { let p = me.cur; if !({
                    let p0 = me.save();
                    (me.eat(&Tok::Dot)
                        && (me._ident()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                    || { me.back(p0); false }
                }) || me.cur == p { break; } } true })
                    && ({ let _ = (
                    ({
                        let p0 = me.save();
                        (me.eat(&Tok::LParen)
                            && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RParen) { break; } if !me._pattern()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::PatAtom, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::PatAtom, from); true }) || (me.committed(p0) && me.expected("\"\"")?))
                            && (me.eat(&Tok::RParen) || (me.committed(p0) && me.expected("RParen")?)))
                        || { me.back(p0); false }
                    })
                    || ({
                        let p0 = me.save();
                        (me.eat(&Tok::LBrace)
                            && (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::RBrace) { break; } if !me._pat_field()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::PatAtom, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::PatAtom, from); true }) || (me.committed(p0) && me.expected("\"\"")?))
                            && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?)))
                        || { me.back(p0); false }
                    })
                ); true }))
                || { me.back(p0); false }
            });
        me.depth -= 1;
        Ok(hit)
    }

    fn _pat_field(&mut self) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                ((matches!(me.peek(), t if t.is_word()) && matches!(me.ahead(1), Tok::Colon))
                    && (me._field_name()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?))
                    && (me.eat(&Tok::Colon) || (me.committed(p0) && me.expected("Colon")?))
                    && (me._pattern()? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?)))
                || { me.back(p0); false }
            })
            || me._ident()?;
        Ok(hit)
    }

    fn _end(&mut self) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                (({ let _ = me.eat(&Tok::Minus); true })
                    && (me.eat_if(matches!(me.peek(), Tok::Int(_))) || (me.committed(p0) && me.expected("\"\"")?)))
                || { me.back(p0); false }
            })
            || me.eat_if(matches!(me.peek(), Tok::Byte(_)));
        Ok(hit)
    }

    fn _if_expr(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (({ let from = me.cur; me.eat(&Tok::If) && ({ let l_i = Capture { from, to: me.cur };
                (me._if_tail(l_i)? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)) }) }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _if_tail(&mut self, l_i: Capture) -> R {
        let me = self;
        let hit = ({
                let p0 = me.save();
                (matches!(me.peek(), Tok::Let)
                    && (me.refuse((me.line_of(l_i), me.here().1), |me| rule!(IfLetExpr))? || (me.committed(p0) && me.refuse((me.line_of(l_i), me.here().1), |me| rule!(IfLetExpr))?)))
                || { me.back(p0); false }
            })
            || ({
                let p0 = me.save();
                (({ let old = std::mem::replace(&mut me.flags.nostruct, true); let hit = me._expr()?; me.flags.nostruct = old; hit })
                    && (me._if_branch()? || (me.committed(p0) && me.expected("LBrace")?))
                    && ({ let _ = ({
                    let p0 = me.save();
                    (me.eat(&Tok::Else)
                        && ((
                        ({
                            let p0 = me.save();
                            (({ let from = me.cur; me.eat(&Tok::If) && ({ let l_i = Capture { from, to: me.cur };
                                (me._if_tail(l_i)? || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?)) }) }))
                            || { me.back(p0); false }
                        })
                        || me._if_branch()?
                    ) || (me.committed(p0) && me.expected("LBrace")?)))
                    || { me.back(p0); false }
                }); true }))
                || { me.back(p0); false }
            });
        Ok(hit)
    }

    fn _if_branch(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (({ let from = me.cur; me.eat(&Tok::LBrace) && ({ let l_b = Capture { from, to: me.cur };
                ((
                ({
                    let p0 = me.save();
                    ((matches!(me.peek(), Tok::Let) || matches!(me.peek(), Tok::Return) || matches!(me.peek(), Tok::While) || matches!(me.peek(), Tok::For) || matches!(me.peek(), Tok::Region) || matches!(me.peek(), Tok::Drop) || matches!(me.peek(), Tok::Break) || matches!(me.peek(), Tok::Continue))
                        && (me.refuse((me.here().0, me.here().1), |me| rule!(IfExprStatements))? || (me.committed(p0) && me.refuse((me.here().0, me.here().1), |me| rule!(IfExprStatements))?)))
                    || { me.back(p0); false }
                })
                || ({
                    let p0 = me.save();
                    (({ let old = std::mem::replace(&mut me.flags.nostruct, false); let hit = me._expr()?; me.flags.nostruct = old; hit })
                        && ((
                        matches!(me.peek(), Tok::RBrace)
                        || me.refuse((me.line_of(l_b), me.here().1), |me| rule!(IfExprStatements))?
                    ) || (me.committed(p0) && me.refuse((me.line_of(l_b), me.here().1), |me| rule!(IfExprStatements))?)))
                    || { me.back(p0); false }
                })
            ) || (me.committed(p0) && me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found()))?))
                && (me.eat(&Tok::RBrace) || (me.committed(p0) && me.expected("RBrace")?)) }) }))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    pub(super) fn _quote(&mut self) -> R {
        let me = self;
        let hit = ({ let old = std::mem::replace(&mut me.flags.quote, true); let hit = (
            me.attempt(|me| Ok(({
                let p0 = me.save();
                (me._type()?
                    && (matches!(me.peek(), Tok::Eof) || (me.committed(p0) && me.expected("\"\"")?)))
                || { me.back(p0); false }
            })))
            || me.attempt(|me| Ok(({
                let p0 = me.save();
                (me._expr()?
                    && (matches!(me.peek(), Tok::Eof) || (me.committed(p0) && me.expected("\"\"")?)))
                || { me.back(p0); false }
            })))
            || me.attempt(|me| Ok(({
                let p0 = me.save();
                (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::Eof) { break; } if !me._s_field()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::Quote, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::Quote, from); true })
                    && (matches!(me.peek(), Tok::Eof) || (me.committed(p0) && me.expected("\"\"")?)))
                || { me.back(p0); false }
            })))
            || me.attempt(|me| Ok(({
                let p0 = me.save();
                (({ let from = me.cur; loop { let p = me.cur; if matches!(me.peek(), Tok::Eof) { break; } if !me._param()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } me.laid(Form::Element, Group::Quote, p); if !me.eat(&Tok::Comma) || me.cur == p { break; } } me.laid(Form::List, Group::Quote, from); true })
                    && (matches!(me.peek(), Tok::Eof) || (me.committed(p0) && me.expected("\"\"")?)))
                || { me.back(p0); false }
            })))
            || me.attempt(|me| Ok(({ let from = me.cur; loop { if matches!(me.peek(), Tok::Eof) { break; } let p = me.cur; if !me._arm()? { me.refuse_past((me.here().0, me.here().1), |me| rule!(ExpectedIdent, found = me.found()))?; } if me.cur == p { break; } me.laid(Form::Item, Group::Quote, p); } me.laid(Form::Lines, Group::Quote, from); true })))
            || ({
                let p0 = me.save();
                (({ let from = me.cur; loop { if me.look(|me| Ok(!me.look(|me| Ok(me._lead_start()?)))) { break; } let p = me.cur; if !me._lead()? { me.expected("\"\\0\"")?; } if me.cur == p { break; } me.laid(Form::Item, Group::Quote, p); } me.laid(Form::Lines, Group::Quote, from); true })
                    && ((
                    ({
                        let p0 = me.save();
                        (me.look(|me| Ok(me._decl_start()?))
                            && (me._module()? || (me.committed(p0) && me.expected("\"\"")?)))
                        || { me.back(p0); false }
                    })
                    || me.many_recovering(
                            Group::Quote,
                            |me| matches!(me.peek(), Tok::Eof),
                            |me| Ok(me._b_item()?),
                            |me| me.refuse_past((me.here().0, me.here().1), |me| rule!(UnexpectedToken, found = me.found())),
                            None::<fn(&mut Self) -> R>,
                        )?
                ) || (me.committed(p0) && me.expected("\"\"")?)))
                || { me.back(p0); false }
            })
        ); me.flags.quote = old; hit });
        Ok(hit)
    }

    fn _lead(&mut self) -> R {
        let me = self;
        let hit = me.eat_if(matches!(me.peek(), Tok::Doc(_)))
            || me._let()?
            || me.splice();
        Ok(hit)
    }

    fn _lead_start(&mut self) -> R {
        let me = self;
        let hit = me.eat_if(matches!(me.peek(), Tok::Doc(_)))
            || me.eat(&Tok::Let)
            || ({
                let p0 = me.save();
                (me.splice()
                    && ((
                    me.eat_if(matches!(me.peek(), Tok::Doc(_)))
                    || me.eat(&Tok::Let)
                    || me.splice()
                    || matches!(me.peek(), Tok::Eof)
                    || me._decl_start()?
                ) || (me.committed(p0) && me.expected("At")?)))
                || { me.back(p0); false }
            });
        Ok(hit)
    }

    pub(super) fn _decl_start(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (!matches!(me.peek(), Tok::Let)
                && (!(matches!(me.peek(), Tok::Fn) && matches!(me.ahead(1), Tok::LParen)) || (me.committed(p0) && me.expected("\"\"")?))
                && (me._item_start()? || (me.committed(p0) && me.expected("At")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }

    fn _alone(&mut self) -> R {
        let me = self;
        let hit = ({
            let p0 = me.save();
            (me.flags.quote
                && ((matches!(me.peek(), Tok::Ident(w) if w == "\0") && (matches!(me.ahead(1), Tok::RParen) || matches!(me.ahead(1), Tok::RBrace))) || (me.committed(p0) && me.expected("\"\\0\"")?))
                && (me.splice() || (me.committed(p0) && me.expected("\"\\0\"")?)))
            || { me.back(p0); false }
        });
        Ok(hit)
    }
}

/// A rule that holds a list, for a reader that lays one out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    AnyType,
    Args,
    ArrayLit,
    Block,
    CAtom,
    CFn,
    Contract,
    DApart,
    DBinders,
    DField,
    DFinish,
    DStart,
    DStop,
    DeclBinder,
    DottedType,
    Effects,
    FnType,
    Foreign,
    ForeignFn,
    Guard,
    HeadPart,
    Impl,
    Import,
    Lambda,
    LambdaHead,
    Lemmas,
    MParams,
    Match,
    Measure,
    Module,
    NamedType,
    OFn,
    OIntrinsic,
    OwnBody,
    PCase,
    Params,
    PatAtom,
    Postfix,
    Primary,
    Proof,
    PropDecl,
    Protocol,
    Quote,
    RecordBody,
    StructBody,
    TBound,
    TacArm,
    TacArms,
    Tactic,
    Tactics,
    TupleType,
    TypeArgs,
    TypeBinder,
    Values,
}

impl Group {
    /// What the grammar's `group` lines call the list, empty where none does.
    pub fn called(self) -> &'static str {
        match self {
            Group::Params | Group::MParams | Group::OFn | Group::OIntrinsic | Group::CFn | Group::Lambda | Group::LambdaHead => "parameters",
            Group::Args | Group::Values => "arguments",
            Group::RecordBody | Group::StructBody => "fields",
            Group::ArrayLit => "elements",
            Group::Import => "names",
            Group::PatAtom | Group::HeadPart => "patterns",
            Group::Match => "arms",
            Group::Module | Group::Impl | Group::Protocol | Group::Contract | Group::OwnBody => "declarations",
            Group::Effects | Group::Measure => "clauses",
            Group::DStart | Group::DField | Group::DStop | Group::DFinish | Group::DApart => "steps",
            _ => "",
        }
    }
}

/// The groups whose lists have a separator, in the grammar's order.
pub const LISTS: &[&str] = &["parameters", "arguments", "fields", "elements", "names", "patterns"];
