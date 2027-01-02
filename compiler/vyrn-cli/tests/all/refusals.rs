//! The refusal census: one minimal program per ownership refusal, the
//! sentence it gets, and which pass states it. It pins the sentences so they do
//! not move.
//!
//! Each row runs twice: `vyrn check` must print the table's wording, and
//! `VYRN_NO_KERNEL=1 vyrn check` stands the kernel aside to attribute it.
//!
//! A row holds one error, so accumulation is pinned by fixtures instead:
//! `examples/expected/mustuse_abandoned.stderr` and
//! `refusals/r31_stream_disposed_twice.vyrn`.

use std::path::{Path, PathBuf};

use crate::common;
use common::vyrn;

/// Which pass states a row's refusal, measured by standing the kernel aside.
#[derive(PartialEq, Eq, Debug)]
enum Kernel {
    /// The kernel's own. `VYRN_NO_KERNEL=1` accepts the program.
    Its,
    /// Another pass's: the refusal survives `VYRN_NO_KERNEL=1`, word for word.
    Elsewhere,
}

/// One row. `says` is the whole message without the `fix:`/`note:` menu.
struct Row {
    file: &'static str,
    rule: &'static str,
    says: &'static str,
    kernel: Kernel,
}

const fn row(file: &'static str, rule: &'static str, says: &'static str, kernel: Kernel) -> Row {
    Row {
        file,
        rule,
        says,
        kernel,
    }
}

/// One row per refusal site.
fn census() -> Vec<Row> {
    vec![
        row(
            "r01_store_element.vyrn",
            "rule 2: an element read may not be stored",
            "`b.xs[0]` may not be stored into `push(..)`: it is read out of a place that owns it",
            Kernel::Its,
        ),
        row(
            "r02_store_read_parameter_field.vyrn",
            "rule 2: a field of a `read` parameter may not be stored",
            "`h.meta[0]` may not be stored into `push(..)`: it is a `read` parameter",
            Kernel::Its,
        ),
        row(
            "r03_store_projection.vyrn",
            "rule 2: a projection is a borrow of its root, whatever the root is",
            "`d.title` may not be stored into `push(..)`: it is read out of a place that owns it",
            Kernel::Its,
        ),
        row(
            "r04_whole_after_a_hole.vyrn",
            "a name with a hole may not be used whole",
            "`p.name` was taken out of `p` here\nline 10: ... and `p` is used as a whole here, \
             with the hole still in it",
            Kernel::Its,
        ),
        row(
            "r05_alias_then_write.vyrn",
            "a write to a place ends every alias that reads out of it",
            "`t.xs[..]` is written here while `before` still reads out of it\nline 9: ... and \
             `before` is used again here",
            Kernel::Its,
        ),
        row(
            "r06_use_after_consume.vyrn",
            "rule 1: a `consume` parameter takes ownership",
            "`x` is used here but was already consumed by `take(..)` on line 8\n  (a `consume` \
             parameter takes ownership; the value can't be used afterward)",
            Kernel::Its,
        ),
        row(
            "r07_moved_into_a_binding.vyrn",
            "rule 1: a move into a binding, and a use of the source after it",
            "`s` was moved here into the binding `t`\nline 5: ... and `s` is used again here",
            Kernel::Its,
        ),
        row(
            "r08_take_an_element.vyrn",
            "`consume` reaches a field, never an element",
            "`xs[0]` may not be taken: an element is not a place a take reaches",
            Kernel::Its,
        ),
        row(
            "r09_nothing_to_take.vyrn",
            "`consume` with nothing to take",
            "`consume` here has nothing to take: the value is already owned, so there is no \
             place to leave a hole in",
            Kernel::Its,
        ),
        row(
            "r10_consume_module_state.vyrn",
            "module state may not be taken: a prefix `consume`",
            "module state `names` may not be passed to a `consume` parameter via `take(..)`: \
             nothing may take ownership of module state (it lives for the whole module and is \
             never dropped)",
            Kernel::Its,
        ),
        row(
            "r11_consume_a_read_parameter.vyrn",
            "rule 2: a prefix `consume` of a `read` parameter",
            "`ys` may not be passed to a `consume` parameter via `take(..)`: it is a `read` \
             parameter",
            Kernel::Its,
        ),
        row(
            "r12_module_state_to_a_consume_parameter.vyrn",
            "module state may not be taken: a `consume` parameter",
            "module state `names` may not be passed to a `consume` parameter via `take(..)`: \
             nothing may take ownership of module state (it lives for the whole module and is \
             never dropped)",
            Kernel::Its,
        ),
        row(
            "r13_read_parameter_to_a_consume_parameter.vyrn",
            "rule 2: a whole `read` parameter to a `consume` parameter",
            "`ys` may not be passed to a `consume` parameter via `take(..)`: it is a `read` \
             parameter",
            Kernel::Its,
        ),
        row(
            "r14_projection_to_a_consume_parameter.vyrn",
            "rule 2: a projection to a `consume` parameter",
            "`d.title` may not be passed to a `consume` parameter via `take(..)`: it is read \
             out of a place that owns it",
            Kernel::Its,
        ),
        row(
            "r15_return_module_state.vyrn",
            "module state may not be taken: a `return`",
            "`names` may not be returned: it is module state, which nothing may take, and a \
             return is owned",
            Kernel::Its,
        ),
        row(
            "r16_return_a_field_of_a_read_parameter.vyrn",
            "rule 2 at the return: a field of a `read` parameter",
            "`d.title` may not be returned: it is a `read` parameter, and a return is owned",
            Kernel::Its,
        ),
        row(
            "r17_export_returns_a_borrow.vyrn",
            "an exported function owns its result",
            "`s` may not be returned from an exported function: it is a `read` parameter, and \
             the JS caller releases what it is handed",
            Kernel::Its,
        ),
        row(
            "r18_return_a_read_parameter.vyrn",
            "rule 2 at the return: a whole `read` parameter",
            "`ys` may not be returned: it is a `read` parameter, and a return is owned",
            Kernel::Its,
        ),
        row(
            "r19_read_parameter_wrapped_in_the_result.vyrn",
            "rule 2 through a wrapper: a `read` parameter put into the result",
            "`s` may not be put into `Some(..)`: it is a `read` parameter",
            Kernel::Its,
        ),
        row(
            "r20_drop_after_consume.vyrn",
            "rule 1 at the drop: what a `consume` parameter took is gone",
            "`a` is dropped here but was already consumed by `take(..)` on line 6",
            Kernel::Its,
        ),
        row(
            "r21_drop_a_borrow.vyrn",
            "rule 4 at the drop: the place that owns a value releases it",
            "`owned` may not be dropped: it is read out of a place that owns it",
            Kernel::Its,
        ),
        row(
            "r22_drop_with_a_hole.vyrn",
            "`drop` releases the whole binding, and a take left a hole",
            "`p` may not be dropped: `p.name` was taken out of it on line 17, and `drop` \
             releases the whole binding",
            Kernel::Its,
        ),
        row(
            "r23_modify_is_exclusive.vyrn",
            "a `modify` borrow is exclusive",
            "`a` is passed to `bump` as `modify` and read again in the same call: a `modify` \
             borrow is exclusive",
            // The kernel states it by path, with the `consume` rule
            // (`Kernel::exclusive`).
            Kernel::Its,
        ),
        row(
            "r24_capture_that_outlives_the_call.vyrn",
            "a closure that outlives the call may not capture a borrow",
            // The kernel reads which captures a lambda body reads from
            // `NameInfo::closure_reads`.
            "`s` may not be captured by a closure that outlives this call: it is a `read` \
             parameter",
            Kernel::Its,
        ),
        row(
            "r25_consume_inside_a_loop.vyrn",
            "rule 1 across a back edge",
            "`x` is consumed by `take(..)` inside a loop, so it would be used again on the next \
             iteration",
            Kernel::Its,
        ),
        row(
            "r26_rebuild_a_borrowed_receiver.vyrn",
            "a rebuilding builtin takes its receiver",
            "`mt` is read out of `h.meta` here: a place that owns it\nline 7: ... and \
             `push(..)` takes `mt`, so `mt` must be a value of its own",
            Kernel::Its,
        ),
        row(
            "r27_borrow_to_a_builtin_consume.vyrn",
            "rule 2: a `read` parameter to a builtin that declares `consume`",
            "`xs` may not be stored into `fromArray(..)`: it is a `read` parameter",
            Kernel::Its,
        ),
        row(
            "r28_return_a_capture_from_a_closure.vyrn",
            "a closure's result is its caller's, and a capture is not its to give",
            "`s` may not be returned from a closure: it is a captured binding, and the \
             closure's result is its caller's",
            Kernel::Its,
        ),
        row(
            "r29_for_in_consume_module_state.vyrn",
            "module state may not be taken: `for .. in consume`",
            "module state `names` may not be consumed by the `for .. in consume` loop: nothing \
             may take ownership of module state (it lives for the whole module and is never \
             dropped)",
            Kernel::Its,
        ),
        row(
            "r30_stream_never_disposed.vyrn",
            "a must-use obligation is discharged on every path",
            "`s` is a `Stream<Int64>` and is never disposed",
            Kernel::Its,
        ),
        row(
            "r31_stream_disposed_twice.vyrn",
            "a must-use obligation is discharged exactly once",
            "`s` is a `Stream<Int64>` and is disposed more than once",
            Kernel::Its,
        ),
        row(
            "r32_region_store_escapes.vyrn",
            "a value the region allocated may not be stored where it outlives the region",
            "cannot store a heap value into `kept`, which outlives the enclosing `region` (it \
             would dangle when the region frees). Move `kept` inside the region, or compute a \
             non-heap result to carry out.",
            Kernel::Elsewhere,
        ),
        row(
            "r33_region_consume_escapes.vyrn",
            "a `consume` parameter may not take a value the region frees",
            "cannot hand a heap value to argument 1 of `take`, which is `consume`, inside a \
             `region`. The region frees the value at its closing brace, so the callee cannot \
             own it. Move the call out of the region, or pass a value that holds no heap.",
            Kernel::Elsewhere,
        ),
        row(
            "r34_read_parameter_into_a_builtin_consume_slot.vyrn",
            "rule 2: a `read` parameter into a builtin's `consume` argument",
            "`s` may not be stored into `push(..)`: it is a `read` parameter",
            Kernel::Its,
        ),
        row(
            "r35_write_into_a_second_name_for_a_read_parameter.vyrn",
            "rule 2: a store into a part of a second name for a parameter",
            "`c` may not be written through the field `name`: it is a second name for the \
             `read` parameter `r`",
            Kernel::Its,
        ),
        row(
            "r36_modify_a_second_name_for_a_read_parameter.vyrn",
            "rule 2: a second name for a parameter into a `modify` argument",
            "`c` may not be passed to a `modify` parameter via `lengthen(..)`: it is a second \
             name for the `read` parameter `r`",
            Kernel::Its,
        ),
        row(
            "r37_join_of_a_borrow_then_an_owned_if_arm.vyrn",
            "rule 2: a join of a borrow and a made value is a borrow (#518)",
            "`m` may not be returned: it is a second name for the `read` parameter `xs`, and a return \
             is owned",
            Kernel::Its,
        ),
        row(
            "r38_join_of_an_owned_then_a_borrowed_if_arm.vyrn",
            "rule 2: the same, with the owned arm first (#518)",
            "`m` may not be returned: it is a second name for the `read` parameter `xs`, and a return \
             is owned",
            Kernel::Its,
        ),
        row(
            "r39_join_of_a_borrowed_then_an_owned_match_arm.vyrn",
            "rule 2: a match join of a borrowed payload and a made value is a borrow (#518)",
            "`m` may not be returned: it is a second name for the `read` parameter `o`, and a return \
             is owned",
            Kernel::Its,
        ),
        row(
            "r40_join_of_an_owned_then_a_borrowed_match_arm.vyrn",
            "rule 2: the same, with the owned arm first (#518)",
            "`m` may not be returned: it is a second name for the `read` parameter `o`, and a return \
             is owned",
            Kernel::Its,
        ),
        row(
            "r41_read_parameter_of_a_type_parameter_into_consume_self.vyrn",
            "rule 2: a generic as written judges `T` as owning heap",
            "`x` may not be passed to a `consume` parameter via `eat(..)`: it is a `read` parameter",
            Kernel::Its,
        ),
        row(
            "r42_fn_value_used_after_a_move_into_a_literal.vyrn",
            "rule 1: a literal part takes a `fn` value, which can own its captures",
            "`f` was moved here into a literal\nline 7: ... and `f` is used again here",
            Kernel::Its,
        ),
        row(
            "r43_function_value_of_a_consume_parameter.vyrn",
            "a function value reads every argument, so its target takes each by `read`",
            "`grow` cannot be used as a function value: it takes `c` by `consume`, and a `fn` \
             type reads every argument",
            Kernel::Elsewhere,
        ),
        row(
            "r44_consume_and_read_in_one_call.vyrn",
            "a `consume` argument may not overlap another argument of the same call",
            "`x` is consumed by `g(..)`, and `x` is passed to the same call, so the callee could \
             read what it frees",
            Kernel::Its,
        ),
        row(
            "r45_a_group_record_read_whole_before_its_check.vyrn",
            "a group of stores into a `where` record reads the record whole",
            "`c` is read whole while a store into its field leaves its `where` rule unchecked",
            Kernel::Elsewhere,
        ),
        row(
            "r46_a_call_while_a_callers_group_is_open.vyrn",
            "a group of stores into a `modify` parameter calls a function",
            "`next` may read the caller's `c` while a store into its field leaves its `where` \
             rule unchecked",
            Kernel::Elsewhere,
        ),
        row(
            "r47_an_exit_while_a_callers_group_is_open.vyrn",
            "a group of stores into a `modify` parameter has an exit",
            "`?` leaves `c` with its `where` rule unchecked",
            Kernel::Elsewhere,
        ),
        row(
            "r48_read_whole_with_a_hole.vyrn",
            "a name with a hole may not be read whole",
            "`p.name` was taken out of `p` here\nline 10: ... and `p` is used as a whole here, \
             with the hole still in it",
            Kernel::Its,
        ),
        row(
            "r49_a_group_that_ends_with_its_rule_false.vyrn",
            "a group of stores whose rule check the facts prove false",
            "this group of stores into `c` ends after line 8 with `c.a` longer than `c.b`, which \
             breaks the `where` rule of `Cols`",
            Kernel::Elsewhere,
        ),
        row(
            "r50_lambda_returns_its_read_parameter.vyrn",
            "rule 2: a lambda takes each parameter by `read`",
            "`s` may not be returned: it is a `read` parameter, and a return is owned",
            Kernel::Its,
        ),
        row(
            "r51_a_map_key_the_value_changes.vyrn",
            "a store whose value changes the heap key it moves",
            "`k` is moved into `m` by this store, but the value changes `k` first",
            Kernel::Elsewhere,
        ),
        row(
            "r52_an_element_stored_from_its_sibling.vyrn",
            "rule 2: an element read may not be stored into an element",
            "`xs[j]` may not be stored into `xs`: it is read out of a place that owns it",
            Kernel::Its,
        ),
        row(
            "r53_a_clause_names_a_later_parameter.vyrn",
            "a parameter's clause reads only earlier parameters",
            "the `where` clause of parameter `i` names `b`, which is no parameter declared before it",
            Kernel::Elsewhere,
        ),
        row(
            "r54_a_clause_names_a_consume_parameter.vyrn",
            "a parameter's clause reads no `consume` parameter",
            "the `where` clause of parameter `i` reads `b`, a `consume` parameter the body may change",
            Kernel::Elsewhere,
        ),
        row(
            "r55_a_clause_multiplies_two_values.vyrn",
            "a parameter clause multiplies no two values",
            "a `where` clause multiplies `value` by `n`, and only a conjunct of a result clause or a \
             loop invariant of a function with a `proof` block multiplies two values",
            Kernel::Elsewhere,
        ),
        row(
            "r56_a_function_value_with_a_clause.vyrn",
            "a function with a parameter clause is no function value",
            "`at` cannot be used as a function value: its parameter `i` has a `where` clause, and a \
             call through a `fn` value checks none",
            Kernel::Elsewhere,
        ),
        row(
            "r57_a_clause_on_a_gen_fn.vyrn",
            "the host enters a `gen fn` with no call row",
            "`pick` may not carry a `where` clause on a parameter: the host calls it by name and \
             checks no clause",
            Kernel::Elsewhere,
        ),
        row(
            "r58_a_clause_on_an_export_extern_fn.vyrn",
            "the host enters an `export extern fn` with no call row",
            "`at` may not carry a `where` clause on a parameter: the host calls it by name and checks \
             no clause",
            Kernel::Elsewhere,
        ),
        row(
            "r59_a_clause_beside_a_fn_parameter.vyrn",
            "a call binds a `fn` parameter apart from its arguments",
            "`apply` may not carry a `where` clause on a parameter: it takes a `fn` parameter, which a \
             call binds apart from its arguments",
            Kernel::Elsewhere,
        ),
        row(
            "r60_a_clause_on_a_modify_parameter.vyrn",
            "a parameter's clause sits only on a `read` parameter",
            "the `where` clause of parameter `t` reads `t`, a `modify` parameter the body may change",
            Kernel::Elsewhere,
        ),
        row(
            "r61_a_wider_record_inside_an_array.vyrn",
            "width applies at the top of a value: an array element",
            "`f` argument 1 expects Array<B>, found Array<W>",
            Kernel::Elsewhere,
        ),
        row(
            "r62_a_wider_record_inside_an_option.vyrn",
            "width applies at the top of a value: an `Option` payload",
            "`f` argument 1 expects Option<B>, found Option<W>",
            Kernel::Elsewhere,
        ),
        row(
            "r63_a_wider_record_a_function_value_returns.vyrn",
            "width applies at the top of a value: a function value's result",
            "`mk` returns W, but the expected function type `fn() -> B` returns B",
            Kernel::Elsewhere,
        ),
        row(
            "r64_a_wider_record_a_function_value_takes.vyrn",
            "width applies at the top of a value: a function value's parameter",
            "`use` expects a B argument, but `call` will pass it W",
            Kernel::Elsewhere,
        ),
        row(
            "r65_a_wider_record_inside_a_record_field.vyrn",
            "width applies at the top of a value: a record field",
            "`f` argument 1 expects H, found HW",
            Kernel::Elsewhere,
        ),
        row(
            "r66_a_function_argument_whose_result_misfits.vyrn",
            "a function argument returns what its parameter's type returns",
            "`call` argument 1 expects Int64, found String",
            Kernel::Elsewhere,
        ),
        row(
            "r67_a_type_argument_no_field_mentions.vyrn",
            "a type argument counts where no field mentions it",
            "`f` argument 1 expects Handle<Person>, found Handle<Order>",
            Kernel::Elsewhere,
        ),
        row(
            "r68_a_result_clause_sums_only_int64.vyrn",
            "a sum in a result clause is over Int64",
            "the `where` clause on the result of `half` may compare only `value`, a `read` or \
             `modify` parameter, the `.length`, `.byteLength` or integer field of one, the \
             `.length` of a field of one, `old(e)` of a parameter or a part of one, and \
             integer literals, of one integer type, or sums and literal multiples of them over \
             `Int64`, joined by `&&` and `||` and negated by `!`",
            Kernel::Elsewhere,
        ),
        row(
            "r69_a_result_clause_names_no_parameter.vyrn",
            "a result clause names only parameters",
            "the `where` clause on the result of `clamp` names `hi`, which is no parameter of \
             `clamp`",
            Kernel::Elsewhere,
        ),
        row(
            "r70_a_result_clause_names_a_consume_parameter.vyrn",
            "a result clause reads no `consume` parameter",
            "the `where` clause on the result of `size` reads `xs`, a `consume` parameter the \
             body may change",
            Kernel::Elsewhere,
        ),
        row(
            "r71_a_glued_hole_takes_a_name.vyrn",
            "a hole glued to a word takes a Name",
            "a hole glued to a word writes part of a name, so it takes a `Name`, found String",
            Kernel::Elsewhere,
        ),
        row(
            "r72_an_array_of_code_in_a_hole.vyrn",
            "a hole takes no Array<Code>",
            "cannot splice an `Array<Code>` into a code quote",
            Kernel::Elsewhere,
        ),
        row(
            "r73_an_option_of_code_in_a_hole.vyrn",
            "a hole takes no Option<Code>",
            "cannot splice an `Option<Code>` into a code quote",
            Kernel::Elsewhere,
        ),
        row(
            "r76_release_moves_self.vyrn",
            "a release takes `self` apart, and nothing else may own it",
            "`self` may not be moved out of its `release`: a new owner would release it again",
            Kernel::Its,
        ),
        row(
            "r77_an_impl_of_a_kernel_protocol_outside_its_types_module.vyrn",
            "an impl of MustUse, Owned or Copy is declared in its type's module",
            "`impl MustUse for Json` must be declared in `std/json`, the module that declares \
             `Json`",
            Kernel::Elsewhere,
        ),
        row(
            "r78_a_protocol_method_named_like_an_unreached_std_function.vyrn",
            "a std function no reached body calls or spells leaves the link, so a method \
             named like it collides with nothing",
            "`alt` may not be returned: it is a `read` parameter, and a return is owned",
            Kernel::Its,
        ),
        row(
            "r79_a_protocol_call_names_no_protocol.vyrn",
            "the protocol of `x::P.m(..)` is a protocol",
            "`Square` is not a protocol, so `s::Square.area(..)` calls nothing",
            Kernel::Elsewhere,
        ),
        row(
            "r80_a_protocol_call_names_a_method_the_protocol_lacks.vyrn",
            "the protocol of `x::P.m(..)` declares `m`",
            "protocol `Shape` declares no method `area`",
            Kernel::Elsewhere,
        ),
        row(
            "r81_a_protocol_call_through_copy.vyrn",
            "a call through a prelude protocol needs the receiver's impl of it",
            "this copies a value of `Square`, which has a release and no `impl Copy`, so both \
             copies would release it",
            Kernel::Elsewhere,
        ),
        row(
            "r82_two_impls_declare_one_method.vyrn",
            "a method two impls declare for one receiver names its protocol",
            "`area` is ambiguous: protocols Area, Solid all implement it for this receiver; \
             call `s::Area.area(..)` to pick one",
            Kernel::Elsewhere,
        ),
        row(
            "r83_two_bounds_declare_one_method.vyrn",
            "a method two bounds declare names its protocol",
            "`area` is ambiguous: protocols Area, Solid all declare it for this receiver; call \
             `x::Area.area(..)` to pick one",
            Kernel::Elsewhere,
        ),
        row(
            "r84_main_calls_a_gen_fn.vyrn",
            "only a gen fn, a test or a bench calls a gen fn",
            "`g` is a `gen fn`, so only a `gen fn`, a test, a bench or the `from` of an import may \
             call it; make the caller a `gen fn`",
            Kernel::Elsewhere,
        ),
        row(
            "r85_schema_of_a_type_parameter.vyrn",
            "schemaOf and jsonSchema read a declaration, never a type parameter",
            "`schemaOf` reads the declaration of its type, and `T` is a type parameter; write the \
             type itself",
            Kernel::Elsewhere,
        ),
        row(
            "r86_a_read_parameter_does_not_release_a_must_use_value.vyrn",
            "a `read` parameter borrows a must-use value, and the caller keeps the obligation",
            "`xs` (line 6) is released although the body does not own it",
            Kernel::Its,
        ),
        row(
            "r87_a_for_over_a_read_stream_parameter.vyrn",
            "a `for` takes the stream it pulls, as `close` does",
            "`s` may not be consumed: it is a `read` parameter",
            Kernel::Its,
        ),
        row(
            "r88_a_must_use_temporary_in_a_read_position.vyrn",
            "a must-use temporary fills only a position that takes it",
            "`fromArray(..)` is a `Stream<Int64>` and is never disposed",
            Kernel::Its,
        ),
        row(
            "r89_a_store_over_a_held_must_use_value.vyrn",
            "a store over a held must-use value would release it undisposed",
            "`t` holds a must-use value, and a store over it would release it undisposed",
            Kernel::Its,
        ),
        row(
            "r90_a_break_out_of_a_loop_that_owns_must_use_elements.vyrn",
            "a loop that takes its container owns each must-use element",
            "`t` does not reach every element of `xs`: a `break` or a `return` leaves the rest \
             undisposed",
            Kernel::Its,
        ),
        row(
            "r92_a_match_consume_binder_owns_a_must_use_payload.vyrn",
            "a binder of a match consume arm owns its payload",
            "`t` is a `Tok` and is never disposed",
            Kernel::Its,
        ),
        row(
            "r93_a_namespace_member_the_module_does_not_export.vyrn",
            "a namespace reaches exported declarations only",
            "namespace `s` (module `std/strings`) has no exported member `noSuchThing`: \
             namespaces reach exported declarations only, one level deep",
            Kernel::Elsewhere,
        ),
        row(
            "r94_an_import_of_a_name_the_module_does_not_export.vyrn",
            "an import names an exported declaration",
            "`takeIdentity` exists in `std/collections/slots` but is not exported: add `export` to its \
             declaration",
            Kernel::Elsewhere,
        ),
        row(
            "r95_an_import_of_a_name_another_module_defines.vyrn",
            "an import names a declaration of the module it imports from",
            "`panic` is not defined in `std/arrays` (it lives in `std/assert`)",
            Kernel::Elsewhere,
        ),
        row(
            "r96_an_import_of_a_name_no_module_defines.vyrn",
            "an import names a declaration that exists",
            "`std/strings` does not define `noSuchThing`",
            Kernel::Elsewhere,
        ),
        row(
            "r97_a_read_fn_parameter_to_a_consume_fn_parameter.vyrn",
            "rule 2: a `read` fn parameter to a `consume` fn parameter",
            "`cb` may not be passed to a `consume` parameter via `take(..)`: it is a `read` \
             parameter",
            Kernel::Its,
        ),
        row(
            "r98_a_prefix_consume_of_a_part_of_a_field_read.vyrn",
            "rule 2: a prefix `consume` of a part of a field read",
            "`g` may not be consumed: it is read out of a place that owns it",
            Kernel::Its,
        ),
        row(
            "r99_a_dropped_must_use_method_call_result.vyrn",
            "a must-use temporary fills only a position that takes it",
            "`ts.replace(..)` is a `Txn` and is never disposed",
            Kernel::Its,
        ),
        row(
            "r100_a_variant_of_an_enum_the_module_does_not_import.vyrn",
            "a pattern names a variant of an enum the module imports",
            "`First` is a variant of `Race`, which this module does not import: add \
             `import { First } from \"std/task\"`",
            Kernel::Elsewhere,
        ),
        row(
            "r101_a_fork_of_a_call_that_does_not_wait.vyrn",
            "`fork` starts a call that waits",
            "`fork` starts a call that waits, and `square` does not wait",
            Kernel::Its,
        ),
        row(
            "r102_a_fork_with_a_modify_argument.vyrn",
            "a forked call takes every argument as a `consume` parameter does",
            "`fork` hands its task every argument, and argument 1 of `fill` is `modify`: the \
             task may outlive `a`",
            Kernel::Elsewhere,
        ),
        row(
            "r105_a_fork_through_a_function_value.vyrn",
            "`fork` starts a call of a declared function or a method",
            "`fork` starts a call of a declared function or a method, and `f` is a function value",
            Kernel::Elsewhere,
        ),
        row(
            "r106_a_fork_inside_a_region.vyrn",
            "a task may outlive the region's arena",
            "`fork` cannot start a task inside a `region`: the task may outlive the region's arena",
            Kernel::Elsewhere,
        ),
        row(
            "r107_a_fork_of_a_call_that_answers_a_task.vyrn",
            "a task's result holds no scoped value",
            "`fork` cannot start a call that answers `Task<Int64>`, which holds a `Scoped` value",
            Kernel::Elsewhere,
        ),
        row(
            "r108_a_fork_over_a_function_value.vyrn",
            "a task holds no function value",
            "`fork` cannot start `call` over a function value: the task may outlive what the \
             value captures",
            Kernel::Elsewhere,
        ),
        row(
            "r110_a_field_taken_out_of_a_type_another_module_releases.vyrn",
            "only the module that declares a release takes its type apart",
            "`consume k.name` takes apart a `Kid`, and another module declares the release of `Kid`",
            Kernel::Its,
        ),
        row(
            "r111_an_import_of_a_name_a_runtime_module_does_not_export.vyrn",
            "an import names a declaration as its module wrote it",
            "`settle` exists in `std/task` but is not exported: add `export` to its declaration",
            Kernel::Elsewhere,
        ),
        row(
            "r112_a_match_that_takes_apart_a_type_another_module_releases.vyrn",
            "a match that takes its scrutinee takes it apart",
            "`consume s` takes apart a `Slot`, and another module declares the release of `Slot`",
            Kernel::Its,
        ),
        row(
            "r113_an_interpolated_value_with_no_to_string.vyrn",
            "a value a template interpolates has a toString",
            "`toString` needs a number, Bool, or String, found T",
            Kernel::Elsewhere,
        ),
        row(
            "r114_old_outside_a_result_clause.vyrn",
            "only a result clause names a value where the call starts",
            "`old(e)` is the value of `e` where a call starts, so only a result clause \
             names it, and a loop's rule where a call takes `old(xs)` of a `modify` parameter",
            Kernel::Elsewhere,
        ),
        row(
            "r115_a_store_under_a_hole.vyrn",
            "a store under a hole writes into what left",
            "`p.xs` was moved here into `consume`\nline 12: ... and `p.xs[..]` is written here, \
             under the hole",
            Kernel::Its,
        ),
        row(
            "r116_module_state_passed_to_a_call_that_stores_into_it.vyrn",
            "an argument may not read module state the callee stores into",
            "`names` is written here while `names` still reads out of it\nline 13: ... and \
             `names` is read by `grow(..)` again here",
            Kernel::Its,
        ),
        row(
            "r117_a_must_use_value_disposed_inside_a_loop.vyrn",
            "a back edge finds a must-use value as the loop's entry has it",
            "`t` is a `Txn` and is never disposed",
            Kernel::Its,
        ),
        row(
            "r118_a_value_consumed_on_one_path_inside_a_loop.vyrn",
            "a back edge finds an outside name as the loop's entry has it",
            "`xs` is consumed by `eat(..)` inside a loop, so it would be used again on the next \
             iteration",
            Kernel::Its,
        ),
        row(
            "r119_a_name_moved_before_a_loop_and_bound_inside_it.vyrn",
            "a back edge finds an outside name as the loop's entry has it",
            "`xs` (line 8) is bound inside a loop that would use it again on the next turn",
            Kernel::Its,
        ),
        row(
            "r122_a_break_inside_a_statement_that_opens_a_group.vyrn",
            "a group of stores into a `where` record has no `break` or `continue`",
            "`break` leaves `c` with its `where` rule unchecked",
            Kernel::Elsewhere,
        ),
        // The row's own refusal is the second: the store at line 7 has no
        // check before the loop turns. The first is the condition's exit.
        row(
            "r123_a_store_in_a_loop_condition.vyrn",
            "a loop checks the groups it opened before it turns",
            "the `while` condition leaves `c` with its `where` rule unchecked",
            Kernel::Elsewhere,
        ),
        row(
            "r124_a_branch_that_leaves_a_group_false.vyrn",
            "a group of stores whose rule check the facts prove false",
            "this group of stores into `c` ends after line 7 with `c.a` longer than `c.b`, which breaks the `where` rule of `Cols`",
            Kernel::Elsewhere,
        ),
        row(
            "r125_a_value_argument_that_is_no_name.vyrn",
            "a value parameter's argument is a name",
            "`Index` depends on the value of a name, and `3` is not a name; bind it first",
            Kernel::Elsewhere,
        ),
        row(
            "r126_a_result_value_type_over_a_modify_parameter.vyrn",
            "a result's value type names a `read` parameter",
            "`Index<xs>` names `xs`; a parameter's value type names a `read` or `modify` \
             parameter before it, and a result's a `read` one",
            Kernel::Elsewhere,
        ),
        row(
            "r127_a_write_that_breaks_a_live_value_type.vyrn",
            "a write re-proves every live value type that reads the name",
            "`xs` may break the promise of `i` on line 6, which is read later; prove it or end \
             `i` first: it needs `xs.length >= 3`, and the compiler cannot show that here",
            Kernel::Elsewhere,
        ),
        row(
            "r128_a_value_type_inside_another_type.vyrn",
            "a value type stands at the top of its site",
            "`Index` depends on a value, so `Index<xs>` is the whole type of a parameter, a \
             result or a `let`",
            Kernel::Elsewhere,
        ),
        row(
            "r129_a_construction_of_a_value_type.vyrn",
            "a construction of a value type writes each argument",
            "`Index` depends on a value, so its construction writes each argument: `Index<xs>(..)`",
            Kernel::Elsewhere,
        ),
        row(
            "r130_a_value_argument_of_another_kind.vyrn",
            "a value argument has its parameter's type",
            "argument 1 of `Index` is a value of `Map<String, Int64>`, and the parameter is a \
             value of `Array<Int64>`",
            Kernel::Elsewhere,
        ),
        row(
            "r131_an_inline_array_used_after_concat.vyrn",
            "rule 1: `concat` moves both inline arrays into its result",
            "`a` was moved here into `concat(..)`\nline 8: ... and `a` is used again here",
            Kernel::Its,
        ),
        row(
            "r132_an_element_used_after_append.vyrn",
            "rule 1: `append` takes the element it appends",
            "`s` is used here but was already consumed by `append(..)` on line 7\n  (a `consume` \
             parameter takes ownership; the value can't be used afterward)",
            Kernel::Its,
        ),
        row(
            "r133_an_impl_that_demands_more_than_its_protocol.vyrn",
            "an impl may demand less of an argument than its protocol, never more",
            "`impl Sink for Bag` demands more of an argument than `Sink.put` does: an impl may read where the protocol consumes, never the reverse",
            Kernel::Elsewhere,
        ),
        row(
            "r134_a_constructor_parameter_with_no_bound.vyrn",
            "a constructor parameter needs a constructor protocol bound",
            "`F<_>` needs a constructor protocol bound: the bound's impl names the hole",
            Kernel::Elsewhere,
        ),
        row(
            "r135_a_constructor_parameter_without_its_argument.vyrn",
            "a constructor parameter takes exactly one type argument",
            "`F` is a constructor parameter and takes exactly one type argument",
            Kernel::Elsewhere,
        ),
        row(
            "r136_a_constructor_impl_head_with_no_hole.vyrn",
            "a constructor impl names its head with a hole",
            "`impl Mappable for Tree` names no hole: write `Tree<_>`",
            Kernel::Elsewhere,
        ),
        row(
            "r137_a_constructor_impl_head_with_no_hole_among_its_arguments.vyrn",
            "a constructor impl head has exactly one hole",
            "`impl Mappable for Tree<Int64>` needs exactly one `_`",
            Kernel::Elsewhere,
        ),
        row(
            "r138_a_constructor_protocol_member_with_an_untyped_receiver.vyrn",
            "every member of a constructor protocol types its receiver or has none",
            "`size` in constructor protocol `Mixed` must take `self: Self<..>` or no receiver",
            Kernel::Elsewhere,
        ),
        row(
            "r139_a_constructor_argument_that_applies_no_constructor.vyrn",
            "a constructor parameter is inferred from an applied constructor",
            "cannot infer `F`: `Pt` is a record shape, not an application of a constructor; annotate it",
            Kernel::Elsewhere,
        ),
        row(
            "r140_a_static_call_two_protocols_supply.vyrn",
            "a static call names one impl of its type",
            "`Tree.wrap(..)` is ambiguous: protocols `Pointed` and `Boxed` both give `Tree` a static `wrap`",
            Kernel::Elsewhere,
        ),
        row(
            "r151_a_record_field_value_type_not_proved.vyrn",
            "a record's field value type is proved, never checked",
            "`Cursor`'s rule states a field's value type, which no build checks: it needs `k >= \
             0`, and the compiler cannot show that here",
            Kernel::Elsewhere,
        ),
        row(
            "r152_a_field_value_type_names_no_field.vyrn",
            "a field's value type names another field",
            "`Index<ys>` names `ys`, and a field's value type names another field of its record",
            Kernel::Elsewhere,
        ),
        row(
            "r173_a_run_time_body_holds_a_logic_value.vyrn",
            "a value of a std/logic type exists only in proofs",
            "a `Nat` exists only in proofs, and a run-time body cannot hold one",
            Kernel::Elsewhere,
        ),
        row(
            "r174_a_theorem_its_tactics_do_not_prove.vyrn",
            "a theorem whose tactics leave a goal open is refused at its name",
            "theorem `wrong` is not proved: no tactic closes the goal, at the goal \
             `|- 0 == Zero * Zero + 1`",
            Kernel::Elsewhere,
        ),
        row(
            "r226_an_open_goal_names_its_hypotheses_as_written.vyrn",
            "an open goal is printed in Vyrn, each hypothesis under the name its arm gave it",
            "theorem `t` is not proved: no tactic closes the goal, at the goal `k: Nat, ih: \
             oddSum(k) == k * k |- oddSum(k) + 2 * k + 1 == Succ(k) * Succ(k)`",
            Kernel::Elsewhere,
        ),
        row(
            "r227_omega_refuses_a_claim_with_no_linear_proof.vyrn",
            "omega proves only what follows linearly from the facts among the hypotheses",
            "theorem `wrong` is not proved: `omega` finds no linear proof, at the goal `a: Nat, b: Nat, h: a + b == b + 2 |- a == 3`",
            Kernel::Elsewhere,
        ),
        row(
            "r229_omega_refuses_an_order_with_no_linear_proof.vyrn",
            "omega proves an order only where it follows linearly from the equations and orders among the hypotheses",
            "theorem `wrong` is not proved: `omega` finds no linear proof, at the goal `a: Nat, b: Nat, h: a <= b |- b <= a`",
            Kernel::Elsewhere,
        ),
        row(
            "r230_cases_reads_only_the_theorems_parameters.vyrn",
            "a proposition cases splits on reads the theorem's parameters and the fields a constructor's arm binds, never a proof an arm binds",
            "theorem `wrong` is not proved: a tactic's expression reads the theorem's parameters and the names a constructor's arm binds, and `h` is neither",
            Kernel::Elsewhere,
        ),
        row(
            "r231_a_logic_body_holds_no_while_loop.vyrn",
            "a logic function's body holds `let`, `if`, `return`, a `for` over an array and writes of whole names, and no `while`",
            "theorem `wrong` is not proved: `spin`'s body holds a statement at line 5 the logic has no meaning for: it reads `let`, `if`, `return`, `for` over an array and the write of a whole name",
            Kernel::Elsewhere,
        ),
        row(
            "r232_a_theorem_reads_no_call_that_changes_its_argument.vyrn",
            "a theorem reads no call of a function with a modify parameter",
            "theorem `wrong` is not proved: `bump` changes its argument `n`, and a call in the logic only answers a value",
            Kernel::Elsewhere,
        ),
        row(
            "r233_a_logic_function_recurses_on_a_field_of_its_matched_parameter.vyrn",
            "a logic function recurses on a field of the parameter its whole-body match reads",
            "theorem `wrong` is not proved: `swap` recurses on no field of its matched parameter",
            Kernel::Elsewhere,
        ),
        row(
            "r234_a_logic_function_recurses_only_in_its_whole_body_match.vyrn",
            "a logic function recurses only through the match that is its whole body",
            "theorem `wrong` is not proved: `again` calls itself outside a `match` on a parameter that is its whole body",
            Kernel::Elsewhere,
        ),
        row(
            "r256_a_proof_case_names_an_obligation_of_its_body.vyrn",
            "a proof block's case names an obligation vcgen states for its body",
            "the proof of `countUp` does not hold: no obligation is named `loop.ends`; the body's are `loop.entry`, `fits`, `loop.keeps`, `result`",
            Kernel::Elsewhere,
        ),
        row(
            "r257_a_linear_obligation_is_closed_by_omega.vyrn",
            "an obligation of a body is closed only by omega, ring or bounds",
            "the proof of `countUp` does not hold: `result` is a goal of arithmetic, which `omega`, `ring` and `bounds` close",
            Kernel::Elsewhere,
        ),
        row(
            "r258_a_proof_case_omega_cannot_close_is_refused.vyrn",
            "a proof block's obligation no certificate closes is refused, with its goal",
            "the proof of `countUp` does not hold: `omega; bounds` finds no polynomial proof of `fits`, at the goal `n >= 0, n <= 999, n > i, s >= 0, i >= 0 |- s <= 9223372036854775805`, which is false where `s` is 9223372036854775806",
            Kernel::Elsewhere,
        ),
        row(
            "r301_bounds_needs_a_bound_on_each_factor.vyrn",
            "bounds closes a product's goal only from bounds on its factors",
            "the proof of `square` does not hold: `bounds` finds no polynomial proof of `fits`, at the goal `a >= 0, a * a >= 0 |- a * a <= 9223372036854775807`, which is false where `a` is 9223372036854775806",
            Kernel::Elsewhere,
        ),
        row(
            "r302_bounds_closes_only_a_body_goal.vyrn",
            "bounds closes the goals of a body's proof block, not a theorem's",
            "theorem `twice` is not proved: `bounds` closes the goals of a body's `proof` block",
            Kernel::Elsewhere,
        ),
        row(
            "r303_an_invariant_multiplies_only_under_a_proof.vyrn",
            "a loop invariant multiplies two values only under a proof block",
            "a `where` clause multiplies `i` by `i`, and only a conjunct of a result clause or a \
             loop invariant of a function with a `proof` block multiplies two values",
            Kernel::Elsewhere,
        ),
        row(
            "r304_a_product_is_only_a_conjunct.vyrn",
            "a result clause multiplies two values only in a conjunct",
            "a `where` clause multiplies `n` by `n`, and only a conjunct of a result clause or a \
             loop invariant of a function with a `proof` block multiplies two values",
            Kernel::Elsewhere,
        ),
        row(
            "r316_a_quantifier_is_only_a_clause_conjunct.vyrn",
            "a bounded quantifier stands only as a conjunct of a loop invariant or a result clause",
            "a quantifier `all(k in a..b, P)` or `any(k in a..b, P)` stands only as a conjunct of \
             a loop invariant or a result clause, guarded by `value ==>` or `!value ==>` where \
             the result is a `Bool`, or by `value == N ==>` where `N` is a variant of it, as \
             `None` is of an `Option`, and `P` is a conjunction of comparisons of `Int64` sums \
             and of calls that answer `Bool`, negated or not, whose arguments are names and \
             elements `xs[k]`, `xs[k + 1]` or `xs[k - 1]`",
            Kernel::Elsewhere,
        ),
        row(
            "r317_a_measure_a_halving_turn_may_keep_is_refused.vyrn",
            "a measure the proof cannot show falls on each turn is refused, with its goal",
            "the proof of `search` does not hold: `omega; bounds` finds no polynomial proof of `loop.ends`, at the goal `xs.length >= 0, lo >= 0, hi > lo, xs.length >= hi, hi >= lo + 2 * ((-lo + hi) / 2), hi <= lo + 2 * ((-lo + hi) / 2) + 1, lo + ((-lo + hi) / 2) >= 0, xs.length > lo + ((-lo + hi) / 2), xs[lo + ((-lo + hi) / 2)] > key, ((-lo + hi) / 2) >= -1 |- hi >= lo + ((-lo + hi) / 2) + 2`",
            Kernel::Elsewhere,
        ),
        row(
            "r228_decide_refuses_a_proposition_the_kernel_evaluates_to_false.vyrn",
            "decide closes only a proposition the kernel evaluates to true",
            "theorem `wrong` is not proved: the kernel evaluates the proposition to false, at the goal `|- double(2) != 4`",
            Kernel::Elsewhere,
        ),
        row(
            "r196_a_value_type_base_its_argument_fixes.vyrn",
            "a value type's base is what its argument's type fixes",
            "`sized` argument 2 expects String, found Int64",
            Kernel::Elsewhere,
        ),
        row(
            "r197_a_map_key_without_has.vyrn",
            "a map key's let needs the map to hold it",
            "the promise of `key` on line 7 needs `rows.has(value)`, and nothing shows it holds here",
            Kernel::Its,
        ),
        row(
            "r198_a_map_key_of_another_map.vyrn",
            "a key of one map is no key of another",
            "the call to `keyOf` needs `rows.has(value)`, and nothing shows it holds here",
            Kernel::Its,
        ),
        row(
            "r199_a_let_map_key_of_another_type.vyrn",
            "a let map key takes the map's key type",
            "the value type's rule takes a value of String here, and this value is Int64",
            Kernel::Elsewhere,
        ),
        row(
            "r200_a_rule_calls_a_builtin_that_is_no_read.vyrn",
            "a rule calls only a member that reads its receiver",
            "refinement predicate for `Listed` may call only a `-> Bool` function of its own module, passing its binds",
            Kernel::Elsewhere,
        ),
        row(
            "r201_a_map_key_used_after_remove.vyrn",
            "a remove drops what `has` said of the map",
            "this call drops `rows.has(value)`, which the call to `keyOf` on line 14 needs",
            Kernel::Its,
        ),
        row(
            "r202_a_map_key_parameter_after_remove.vyrn",
            "a remove through a modify parameter drops its keys",
            "this call drops `rows.has(value)`, which the call to `keyOf` on line 10 needs",
            Kernel::Its,
        ),
        row(
            "r203_a_forall_outside_a_result_clause.vyrn",
            "a body holds no forall",
            "a `forall` stands only as a frame conjunct of a result clause: `forall j: K, j != k ==> f(s, j) == f(old(s), j)`, or `forall j: K, f(s, j) == f(old(s), j)` for every key, where `k` is a parameter and `s` a `modify` parameter, or as what the result has at each key of an argument, `forall j: K, f(s, j) ==> g(value, j)`",
            Kernel::Elsewhere,
        ),
        row(
            "r204_a_forall_that_is_no_frame.vyrn",
            "a result clause's forall is a frame",
            "a `forall` stands only as a frame conjunct of a result clause: `forall j: K, j != k ==> f(s, j) == f(old(s), j)`, or `forall j: K, f(s, j) == f(old(s), j)` for every key, where `k` is a parameter and `s` a `modify` parameter, or as what the result has at each key of an argument, `forall j: K, f(s, j) ==> g(value, j)`",
            Kernel::Elsewhere,
        ),
        row(
            "r336_a_body_that_may_add_a_key_keeps_no_frame.vyrn",
            "a body keeps every key only through writes that keep them",
            "the result clause of `grow` keeps every key of `m`, and a write of `m` before this return may add or drop one: only a write whose callee keeps every key, or one at a key `m` holds, keeps them",
            Kernel::Its,
        ),
        row(
            "r205_a_frame_of_a_body.vyrn",
            "no body shows a frame",
            "the `forall` frame of `put` needs an `intrinsic` declaration: the prover cannot show a body keeps it, and it is no run-time check",
            Kernel::Elsewhere,
        ),
        row(
            "r216_a_try_in_a_function_whose_result_is_not_fallible.vyrn",
            "`?` returns its failure in a result type that implements `Fallible`",
            "`?` needs the function to return a type that implements `Fallible`, but it returns Int64",
            Kernel::Elsewhere,
        ),
        row(
            "r217_a_try_whose_failure_the_result_cannot_take.vyrn",
            "`?` returns a failure the result's `fail` takes",
            "`?` propagates the failure Unit, but the function returns Result<Int64, String>, whose failure is String",
            Kernel::Elsewhere,
        ),
        row(
            "r218_a_try_whose_unit_failure_the_result_cannot_carry.vyrn",
            "`?` hands a `Unit` failure only to a result that fails with nothing",
            "`?` propagates a failure of `Unit`, which has no value to hand on, but the function returns Result<Int64, Unit>, whose failure carries one",
            Kernel::Elsewhere,
        ),
        row(
            "r241_a_protocol_kind_takes_a_type_that_implements_it.vyrn",
            "a protocol kind takes a value of a type that implements it",
            "argument 1 of `Key` is a value of `Box`, and the parameter is a value of `Contains`",
            Kernel::Elsewhere,
        ),
        row(
            "r242_a_key_of_a_declared_container_without_has.vyrn",
            "a key of a declared container needs its has",
            "the call to `slot` needs `shelf.has(value)`, and nothing shows it holds here",
            Kernel::Its,
        ),
        row(
            "r243_a_let_key_takes_the_key_type_its_impl_fixes.vyrn",
            "a let key takes the key type its container's impl fixes",
            "the value type's rule takes a value of Int64 here, and this value is String",
            Kernel::Elsewhere,
        ),
        row(
            "r286_a_refinement_value_to_a_modify_parameter_of_its_base.vyrn",
            "a refinement value is written through its base only where the callee restates its rule",
            "`addNine` argument 1 takes Array<Int64> to write, and a write could break the rule of `Small`",
            Kernel::Elsewhere,
        ),
        row(
            "r287_a_removal_from_a_refinement_value.vyrn",
            "a refinement value takes no store into its places and no removal",
            "cannot write into `s` in place: a write could break the rule of `NonEmpty`",
            Kernel::Elsewhere,
        ),
        row(
            "r366_a_some_the_result_clause_cannot_show.vyrn",
            "a returned `Some` proves the rule of a result's `Option` of a value type",
            "the result clause of `find`, `value == Some(y) ==> y >= 0 && y < xs.length`, \
             states a value a variant of the result holds, which no build checks, and this `return` may break \
             it: it needs `i + 1 < xs.length`, and `xs` is a parameter, so the function cannot \
             know what its callers pass",
            Kernel::Elsewhere,
        ),
        row(
            "r367_a_construction_of_a_protocol_kind_value_type.vyrn",
            "a value type over a protocol kind has no constructor",
            "`Key` takes a value of a protocol kind, whose associated type no signature names, so \
             it has no constructor: a `let` of the type checks a value",
            Kernel::Elsewhere,
        ),
        row(
            "r368_a_static_call_on_an_unbound_type_parameter.vyrn",
            "a static call on a type parameter needs a bound that declares the member",
            "`T.unit(..)` calls a static member of `T`'s bound, and `T` has no bound: bound it \
             by a protocol that declares `unit`",
            Kernel::Elsewhere,
        ),
        row(
            "r369_a_string_literal_into_a_type_parameter_with_no_from_string.vyrn",
            "a string literal is a type parameter only under a `FromString` bound",
            "`y` declared T but initializer is String",
            Kernel::Elsewhere,
        ),
        row(
            "r370_an_instance_that_joins_orders_of_two_types.vyrn",
            "an instance of an order over order parameters orders one type",
            "`firstOf` orders by `Then<A, B>`, and these type arguments join orders of different types",
            Kernel::Elsewhere,
        ),
        row(
            "r371_a_generic_order_its_caller_does_not_write.vyrn",
            "a caller writes each order over its parameters that a callee orders by",
            "`firstOf` orders here by `Then<A, B>`, which `pass` does not write, so no call of `pass` answers that it joins orders of one type: write `Then<A, B>` in `pass`",
            Kernel::Elsewhere,
        ),
        row(
            "r372_a_clause_names_its_own_parameter.vyrn",
            "a parameter's clause writes its own value as `value`",
            "the `where` clause of parameter `n` names `n`: a clause writes the value it constrains as `value`",
            Kernel::Elsewhere,
        ),
        row(
            "r373_an_impl_of_a_protocol_without_what_it_requires.vyrn",
            "an impl of a protocol needs an impl of each protocol it requires",
            "`impl Pretty for Point` needs `impl Show for Point`: protocol `Pretty` requires `Show`, so a `T: Pretty` bound grants its members",
            Kernel::Elsewhere,
        ),
        row(
            "r374_an_impl_without_a_theorem_its_protocol_states.vyrn",
            "an impl proves each theorem its protocol states",
            "`impl Combine for Nat` needs `theorem assoc { .. }`: protocol `Combine` states `assoc`, and each impl proves it of its type",
            Kernel::Elsewhere,
        ),
        row(
            "r375_an_impl_proves_a_theorem_its_protocol_does_not_state.vyrn",
            "an impl proves only the theorems its protocol states",
            "protocol `Combine` states no theorem `comm`: an impl proves only the theorems its protocol states",
            Kernel::Elsewhere,
        ),
        row(
            "r376_a_float_field_makes_no_eq_lawful.vyrn",
            "a `Float64` has no meaning in the logic, so no `==` that reads one is proved lawful",
            "theorem `Meters.reflexive` is not proved: `Float64` has no meaning in the logic",
            Kernel::Elsewhere,
        ),
        row(
            "r377_the_logic_reads_nothing_into_a_hash.vyrn",
            "a built-in member with no model, such as `hash`, is opaque to the logic",
            "theorem `allSame` is not proved: the two sides differ, at the goal `a: Int64, b: Int64 |- std.types.builtins.Int64.hash(a) == std.types.builtins.Int64.hash(b)`",
            Kernel::Elsewhere,
        ),
        row(
            "r378_a_clause_bound_names_a_type_parameter.vyrn",
            "a clause's bound names a type parameter, which each call meets or not",
            "`count`'s clause names a bound on `U`, which is no type parameter of `count`: a clause's bound is met or not at each call, by the type there",
            Kernel::Elsewhere,
        ),
        row(
            "r379_a_clause_bound_names_a_protocol.vyrn",
            "a clause's bound names a protocol, or no type could meet it",
            "`count`'s clause holds where a type meets `Sortable`, and `Sortable` is no protocol, so no type meets it",
            Kernel::Elsewhere,
        ),
        row(
            "r380_a_private_field_read_from_another_module.vyrn",
            "a field not marked `export` is read only by the module that declares its type",
            "`Tally`'s field `count` is private to the module that declares `Tally`, so this module cannot read it: mark the field `export`, or call a function `Tally`'s module exports",
            Kernel::Elsewhere,
        ),
        row(
            "r381_a_rule_concludes_its_proposition.vyrn",
            "a rule of a proposition gives a proof of it, so it concludes it",
            "`Even` is no proposition by its rules: its rule `Next` concludes another claim",
            Kernel::Elsewhere,
        ),
        row(
            "r382_a_mock_outside_a_test.vyrn",
            "a mock is set inside a `test` block",
            "`mock` is only available inside a `test` block, and `setUp` calls it",
            Kernel::Elsewhere,
        ),
        row(
            "r383_a_mock_of_a_value.vyrn",
            "a mock names the function it stands for",
            "`mock` takes the name of a declared function first",
            Kernel::Elsewhere,
        ),
        row(
            "r384_a_mock_of_a_generic_function.vyrn",
            "a mock stands for a function with one body",
            "`mock` cannot stand for `same`: it is generic or takes a function, so the program holds a body of it for each use",
            Kernel::Elsewhere,
        ),
        row(
            "r385_a_mock_of_a_generator.vyrn",
            "a mock stands for a function the tests can call",
            "`calls` cannot stand for `made`, a `gen fn`: it runs in the compiler, before any test",
            Kernel::Elsewhere,
        ),
        row(
            "r386_a_mock_of_a_function_that_takes_a_handler.vyrn",
            "a mock stands for a function whose type a function type can take",
            "`mock` cannot stand for `run`: its `h` holds a function, and a function type may not take one",
            Kernel::Elsewhere,
        ),
        row(
            "r391_a_region_in_an_allocator_that_is_no_local.vyrn",
            "a region holds its allocator alone, so the allocator is a local variable",
            "`region in` takes a local variable declared with `let mut`, or a `modify` parameter",
            Kernel::Elsewhere,
        ),
        row(
            "r392_a_region_that_uses_its_allocator.vyrn",
            "nothing in a region uses the region's allocator",
            "`frame` is the allocator of the enclosing `region`, so nothing in the region may use it",
            Kernel::Elsewhere,
        ),
        row(
            "r393_an_await_in_a_region_with_an_allocator.vyrn",
            "a region with an allocator does not wait, or another task would allocate from it",
            "`await` may not stand inside a `region in`: another task would allocate from this region's allocator",
            Kernel::Elsewhere,
        ),
        row(
            "r394_an_allocator_that_is_a_number.vyrn",
            "a region reaches its allocator by its address, so it is a record or a union",
            "`mark` is the allocator of a `region`, and its type `Mark` is no record or union",
            Kernel::Elsewhere,
        ),
        row(
            "r395_two_turns_may_meet_at_one_element.vyrn",
            "an element another turn of a `parallel` loop may touch",
            "two turns of this loop may meet at one element: a turn has `xs[i]` to itself, and this index may be outside it: it needs i <= the value of line 10, and the compiler cannot show that here",
            Kernel::Elsewhere,
        ),
        row(
            "r396_a_turn_writes_a_shared_name.vyrn",
            "a turn of a `parallel` loop writes no name that the turns share",
            "a turn of this loop writes `last`, which every other turn shares: a turn may write only its own elements of an array from outside the loop, or an integer that the turns only add to, or only join by one of `&`, `|` and `^`, and do not read",
            Kernel::Elsewhere,
        ),
        row(
            "r397_a_turn_reads_a_written_array_whole.vyrn",
            "a turn of a `parallel` loop reads no array whole that the turns write",
            "a turn of this loop reads `xs` whole, and other turns write its elements",
            Kernel::Elsewhere,
        ),
        row(
            "r398_a_break_out_of_turns_at_once.vyrn",
            "no turn of a `parallel` loop ends the others",
            "`break` may not leave a loop whose turns run at once: the other turns run to their end",
            Kernel::Elsewhere,
        ),
        row(
            "r399_a_turn_that_prints.vyrn",
            "a turn of a `parallel` loop allocates, traps and loops, and has no other effect",
            "the turns of this `parallel` loop run at once, so their effects are at most `alloc`, `trap`, `unbounded`, and a turn also has `write-output`",
            Kernel::Its,
        ),
        row(
            "r400_a_for_over_turns_at_once.vyrn",
            "`for` runs its turns one after another, so it takes no value whose turns run at once",
            "`for` runs its turns one after another, and Turns gives turns that may run at once",
            Kernel::Elsewhere,
        ),
        row(
            "r401_a_parallel_loop_over_an_array.vyrn",
            "`parallel` takes only a value that implements `Lanes`",
            "`parallel` needs a type that implements `Lanes`, such as what `lanes(n)` of a device gives, found Array<Int64, 3>",
            Kernel::Elsewhere,
        ),
        row(
            "r402_a_float_total.vyrn",
            "a total of a `parallel` loop is an integer, because a sum of floats depends on its order",
            "a turn of this loop writes `sum`, which every other turn shares: a turn may write only its own elements of an array from outside the loop, or an integer that the turns only add to, or only join by one of `&`, `|` and `^`, and do not read",
            Kernel::Elsewhere,
        ),
        row(
            "r403_a_total_a_turn_reads.vyrn",
            "no turn of a `parallel` loop reads a total",
            "a turn of this loop writes `seen`, which every other turn shares: a turn may write only its own elements of an array from outside the loop, or an integer that the turns only add to, or only join by one of `&`, `|` and `^`, and do not read",
            Kernel::Elsewhere,
        ),
        row(
            "r404_a_total_of_two_operators.vyrn",
            "the turns of a `parallel` loop update a total by one operator",
            "a turn of this loop writes `bits`, which every other turn shares: a turn may write only its own elements of an array from outside the loop, or an integer that the turns only add to, or only join by one of `&`, `|` and `^`, and do not read",
            Kernel::Elsewhere,
        ),
        row(
            "r405_an_element_named_before_turns_that_write_it.vyrn",
            "no turn of a `parallel` loop reads what another writes through a name from before it",
            "a turn of this loop reads `row`, a name from before the loop for `rows` or a part of it, and other turns write elements of `rows`",
            Kernel::Elsewhere,
        ),
        row(
            "r406_a_change_in_place_in_a_region_with_an_else.vyrn",
            "a region with an `else` changes no outside value in place",
            "a region with an `else` may not change `names` in place, or read it after assigning it, because the `else` finds it as it was before the region",
            Kernel::Elsewhere,
        ),
        row(
            "r407_an_outside_value_taken_in_a_region_with_an_else.vyrn",
            "a region with an `else` takes no value from outside it",
            "a region with an `else` may not take `names` from outside it, because the `else` finds it as it was before the region",
            Kernel::Its,
        ),
        row(
            "r408_a_way_out_of_a_region_with_an_else.vyrn",
            "a region with an `else` is left only at its end",
            "`break` may not leave a region with an `else`: what the region changed is kept only where it ends",
            Kernel::Elsewhere,
        ),
        row(
            "r409_an_effect_of_a_region_with_an_else.vyrn",
            "a region with an `else` has no effect that its `else` cannot undo",
            "a `region` with an `else` may only do what the `else` can undo, and this one has `write-output`",
            Kernel::Its,
        ),
        row(
            "r410_a_hidden_copy_in_a_region_with_an_else.vyrn",
            "a region with an `else` copies no value that owns heap",
            "a region with an `else` may not change `names` in place, or read it after assigning it, because the `else` finds it as it was before the region",
            Kernel::Elsewhere,
        ),
        row(
            "r411_an_allocator_that_prints.vyrn",
            "an impl's member does at most what the clause of its protocol's member allows",
            "`Places.place` has effects of at most `alloc`, `trap`, `unbounded` in every impl, and `Loud.place` also has `write-output`; `Loud.place` writes output at line 15 via `print`",
            Kernel::Its,
        ),
        row(
            "r412_an_impl_that_states_more_effects.vyrn",
            "an impl states no effect that its protocol's member rules out",
            "`impl Score for Player` states effects of `score` that `Score.score` rules out for its callers: `trap`",
            Kernel::Elsewhere,
        ),
        row(
            "r413_an_outside_value_renamed_in_a_region_with_an_else.vyrn",
            "a region with an `else` gives no value from outside it another owner",
            "a region with an `else` may not take `names` from outside it, because the `else` finds it as it was before the region",
            Kernel::Its,
        ),
        row(
            "r414_an_outside_payload_taken_in_a_region_with_an_else.vyrn",
            "a region with an `else` takes no payload of a value from outside it",
            "a region with an `else` may not take `text` from outside it, because the `else` finds it as it was before the region",
            Kernel::Its,
        ),
        row(
            "r415_an_import_of_no_std_module.vyrn",
            "an import names a module that std has",
            "std has no module `std/nowhere`",
            Kernel::Elsewhere,
        ),
        row(
            "r416_an_import_of_a_name_from_another_std_module.vyrn",
            "an import of a std module that does not exist is told where its names are",
            "std has no module `std/filesystem`: import `readFile` from `std/files`",
            Kernel::Elsewhere,
        ),
        row(
            "r417_a_kept_array_read_outside_a_kernel.vyrn",
            "the elements may be on the device alone, and an index cannot wait for them",
            "`main` reads or writes what a device holds, and only a kernel may",
            Kernel::Its,
        ),
    ]
}

/// A refusal sits where the source spells what it refuses: a must-use
/// temporary at the call that made it, a variant at its pattern, an
/// interpolated value at its hole, a name a loop binds again at the store,
/// a name a loop takes with `consume` at the name.
#[test]
fn a_refusal_sits_where_its_subject_is_spelled() {
    for (file, at) in [
        (
            "r94_an_import_of_a_name_the_module_does_not_export.vyrn",
            "3:10",
        ),
        (
            "r95_an_import_of_a_name_another_module_defines.vyrn",
            "3:10",
        ),
        ("r99_a_dropped_must_use_method_call_result.vyrn", "9:5"),
        ("r113_an_interpolated_value_with_no_to_string.vyrn", "4:16"),
        (
            "r100_a_variant_of_an_enum_the_module_does_not_import.vyrn",
            "13:9",
        ),
        (
            "r119_a_name_moved_before_a_loop_and_bound_inside_it.vyrn",
            "13:9",
        ),
        (
            "r118_a_value_consumed_on_one_path_inside_a_loop.vyrn",
            "15:33",
        ),
    ] {
        let (_, text) = refusal(file, false);
        let (head, _) = split_head(&text);
        assert!(head.ends_with(&format!("{file}:{at}")), "{text}");
    }
}

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/refusals")
}

fn unlicensed_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/unlicensed")
}

/// The command's standard error without the `fix:` and `note:` menu lines.
fn refusal(file: &str, no_kernel: bool) -> (bool, String) {
    refusal_in(dir(), file, no_kernel)
}

/// The command's whole standard error, menu included.
fn whole_refusal_in(dir: PathBuf, file: &str, no_kernel: bool) -> (bool, String) {
    let mut cmd = vyrn();
    cmd.arg("check").arg(dir.join(file));
    if no_kernel {
        cmd.env("VYRN_NO_KERNEL", "1");
    }
    let out = cmd.output().expect("vyrn check");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n"),
    )
}

fn refusal_in(dir: PathBuf, file: &str, no_kernel: bool) -> (bool, String) {
    let path = dir.join(file);
    let mut cmd = vyrn();
    cmd.arg("check").arg(&path);
    if no_kernel {
        cmd.env("VYRN_NO_KERNEL", "1");
    }
    let out = cmd.output().expect("vyrn check");
    let err = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
    let text: Vec<&str> = err
        .lines()
        .filter(|l| !l.trim_start().starts_with("fix:") && !l.trim_start().starts_with("note:"))
        .collect();
    (out.status.success(), text.join("\n"))
}

/// The `file:line:col: ` prefix of the first diagnostic, and the rest.
fn split_head(text: &str) -> (String, String) {
    // A Windows path carries a drive colon, so the prefix is found from the
    // end of the file name: `<path>:<line>:<col>: <message>`.
    match text.find(": ") {
        Some(_) => {
            let mut best = None;
            for (i, _) in text.match_indices(": ") {
                let head = &text[..i];
                if head.rsplit(':').take(2).all(|p| p.parse::<u32>().is_ok()) {
                    best = Some(i);
                    break;
                }
            }
            match best {
                Some(i) => (text[..i].to_string(), text[i + 2..].to_string()),
                None => (String::new(), text.to_string()),
            }
        }
        None => (String::new(), text.to_string()),
    }
}

#[test]
fn the_census_is_what_the_two_passes_say() {
    let mut bad: Vec<String> = Vec::new();
    for r in census() {
        let (ok, text) = refusal(r.file, false);
        if ok {
            bad.push(format!("{}: the checker accepted it", r.file));
            continue;
        }
        let (head, msg) = split_head(&text);
        // A program may draw a second diagnostic; the row is about the first.
        let first = msg
            .split('\n')
            .take(r.says.lines().count())
            .collect::<Vec<_>>()
            .join("\n");
        if first != r.says {
            bad.push(format!(
                "{} ({}): the checker said\n    {}\n  and the table says\n    {}",
                r.file,
                r.rule,
                first.replace('\n', "\n    "),
                r.says.replace('\n', "\n    ")
            ));
            continue;
        }
        let (kok, ktext) = refusal(r.file, true);
        match &r.kernel {
            Kernel::Elsewhere => {
                if kok || ktext != text {
                    bad.push(format!(
                        "{}: the table says another pass gives this, so standing the kernel \
                         aside may not change it; the two runs said\n    {}\n  and\n    {}",
                        r.file,
                        text.replace('\n', "\n    "),
                        ktext.replace('\n', "\n    ")
                    ));
                }
            }
            Kernel::Its => {
                if !kok {
                    bad.push(format!(
                        "{}: the table says the sentence at {head} is the kernel's, so \
                         standing it aside must accept the program; it said\n    {}",
                        r.file,
                        ktext.replace('\n', "\n    ")
                    ));
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "the census has moved:\n  {}",
        bad.join("\n  ")
    );
}

/// The refusals a generator meets while it runs: each needs a generator module
/// and an engine, so they live in `refusals/gen/`, which the editor's column
/// pin does not walk.
#[test]
fn the_generation_refusals_are_what_the_engine_says() {
    let rows = [
        (
            "r74_a_name_that_is_no_identifier.vyrn",
            "generator `badName()` failed: `name` needs one identifier, and \"a b\" is not one",
        ),
        (
            "r75_code_at_text_the_input_does_not_hold.vyrn",
            "generator `badCopy(\"./input.txt\")` failed: `codeAt` was given text that \
             `./input.txt` does not hold at 1:1",
        ),
        (
            "r84_a_generator_output_that_calls_its_generator_deeper.vyrn",
            "generator imports nest more than 32 deep: a generator likely imports \
             itself with a growing argument",
        ),
        (
            "r109_a_generator_that_reflects_its_importer.vyrn",
            "generator `http(\"./r109_a_generator_that_reflects_its_importer\")` failed: \
             `moduleCode` cannot reflect `./r109_a_generator_that_reflects_its_importer`, \
             because `./r109_a_generator_that_reflects_its_importer` imports this generator",
        ),
        (
            "r113_an_island_literal_the_grammar_refuses.vyrn",
            "a ledger line cannot hold `x` here",
        ),
    ];
    for (file, says) in rows {
        let (ok, text) = refusal_in(dir().join("gen"), file, false);
        assert!(!ok, "{file}: accepted");
        assert_eq!(split_head(&text).1, says, "{file}");
        // A written module's key separates its banners with a control byte.
        let (_, whole) = whole_refusal_in(dir().join("gen"), file, false);
        let control = whole.bytes().find(|b| *b < 0x20 && !b"\t\n".contains(b));
        assert_eq!(
            control, None,
            "{file}: stderr holds a control byte\n{whole}"
        );
    }
}

/// One program per refusal of a `=~` pattern, in `refusals/regex`: the grammar's rows
/// the island verdict states, and the builder's rows the core states.
#[test]
fn the_regex_refusals_are_the_catalogues_sentences() {
    let rows = [
        (
            "x01_an_escape_with_no_meaning.vyrn",
            "the escape `\\y` means nothing: a backslash makes only ASCII punctuation literal",
        ),
        (
            "x02_a_repeated_assertion.vyrn",
            "a repeat after an assertion, which matches no character",
        ),
        (
            "x03_an_anchor_in_a_class.vyrn",
            "an anchor or a backreference (`\\z`) cannot stand inside a character class",
        ),
        (
            "x04_a_code_point_past_the_last.vyrn",
            "invalid regex `\\x{110000}`: a code point escape above `10FFFF` or in the surrogates `D800` to `DFFF`",
        ),
        (
            "x05_a_control_escape_with_no_letter.vyrn",
            "a control escape (`\\c`) with no ASCII letter after it",
        ),
        (
            "x06_a_code_point_escape_with_no_digits.vyrn",
            "a code point escape (`\\u`) with no digits of its form: `\\xHH`, `\\uHHHH`, `\\x{H..}`, `\\u{H..}` or `\\o{O..}`",
        ),
        (
            "x08_an_octal_escape.vyrn",
            "an octal escape (`\\0` and a digit), which PCRE reads as a backreference: write `\\x` and two hex digits",
        ),
        (
            "x09_a_pcre_control_form.vyrn",
            "a PCRE control form (`\\K`), which only a backtracking engine has",
        ),
        (
            "x10_a_property_class.vyrn",
            "a Unicode property class (`\\p{..}`) is not supported",
        ),
        (
            "x11_a_range_that_ends_in_a_shorthand.vyrn",
            "a range (`-`) whose end is a shorthand or a class",
        ),
        (
            "x12_a_posix_class_of_no_name.vyrn",
            "a POSIX class (`[:..:]`) whose name is none of alnum, alpha, blank, cntrl, digit, graph, lower, print, punct, space, upper and xdigit",
        ),
        (
            "x13_a_set_operation_with_one_side.vyrn",
            "a class set operation (`&&`, `--` or `~~`) with no members on one side",
        ),
        (
            "x14_a_flag_of_no_meaning.vyrn",
            "a flag (`x`) that is none of `i`, `m` and `s`",
        ),
        (
            "x15_a_group_form_of_no_meaning.vyrn",
            "a group form after `(?` that is none of `:`, a name, flags and `#`",
        ),
        (
            "x16_a_group_name_that_is_no_name.vyrn",
            "a group name that is not a letter or `_` and then letters, digits and `_` up to its closing `>` or `'`",
        ),
        (
            "x17_a_group_name_used_twice.vyrn",
            "invalid regex `(?<a>b)(?<a>c)`: a group name that names two groups",
        ),
        (
            "x18_a_capture_in_a_lookaround.vyrn",
            "invalid regex `a(?=(b))`: a capturing group inside a lookaround: write `(?:..)`",
        ),
        (
            "x19_a_backreference_to_no_group.vyrn",
            "invalid regex `(a)\\2`: a backreference to a group the pattern does not have",
        ),
    ];
    let dir = dir().join("regex");
    let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().to_string()))
        .collect();
    on_disk.sort();
    let listed: Vec<String> = rows.iter().map(|r| r.0.to_string()).collect();
    assert_eq!(
        on_disk, listed,
        "a program with no row, or a row with no program"
    );
    for (file, says) in rows {
        let (ok, text) = refusal_in(dir.clone(), file, false);
        assert!(!ok, "{file}: accepted");
        assert_eq!(split_head(&text).1, says, "{file}");
    }
}

#[test]
fn the_census_covers_the_directory() {
    let mut on_disk: Vec<String> = std::fs::read_dir(dir())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().to_string()))
        .filter(|f| f.ends_with(".vyrn"))
        .collect();
    on_disk.sort();
    let mut listed: Vec<String> = census().iter().map(|r| r.file.to_string()).collect();
    listed.sort();
    assert_eq!(
        on_disk, listed,
        "a program with no row, or a row with no program"
    );
}

/// A second program for a census row's rule. The census's kernel column
/// measures one program per rule, not the rule, so these pin the shapes that
/// program misses.
///
/// `why` names the class: `heap` is a value that owns no heap, which ownership
/// rules still cover; `spelling` is a borrow spelled in a form the row's
/// program does not use (a prefix `consume` of a `read` parameter's field, a
/// match arm's payload binder, a `for .. in consume` over no place).
struct Uncovered {
    file: &'static str,
    row: &'static str,
    says: &'static str,
    why: &'static str,
}

const fn covered(
    file: &'static str,
    row: &'static str,
    says: &'static str,
    why: &'static str,
) -> Uncovered {
    Uncovered {
        file,
        row,
        says,
        why,
    }
}

fn counterexamples() -> Vec<Uncovered> {
    vec![
        covered(
            "u04_whole_after_a_hole_heapless.vyrn",
            "04",
            "`p.name` was taken out of `p` here",
            "heap",
        ),
        covered(
            "u06_use_after_consume_heapless.vyrn",
            "06, 07",
            "`x.id` is used here but was already consumed by `take(..)` on line 8",
            "heap",
        ),
        covered(
            "u09_for_in_consume_with_nothing_to_take.vyrn",
            "09",
            "`consume` here has nothing to take: the loop already owns a container that is \
             not a binding",
            "spelling",
        ),
        covered(
            "u11_prefix_consume_of_a_read_parameters_field.vyrn",
            "11",
            "`d` may not be consumed: it is a `read` parameter",
            "spelling",
        ),
        covered(
            "u12_module_state_to_a_consume_parameter_heapless.vyrn",
            "12",
            "module state `g` may not be passed to a `consume` parameter via `take(..)`: \
             nothing may take ownership of module state (it lives for the whole module and is \
             never dropped)",
            "heap",
        ),
        covered(
            "u13_an_arm_binder_to_a_consume_parameter.vyrn",
            "13",
            "`v` may not be passed to a `consume` parameter via `take(..)`: it is a second \
             name for the `read` parameter `o`",
            "spelling",
        ),
        covered(
            "u25_consume_inside_a_loop_heapless.vyrn",
            "25",
            "`x` is consumed by `take(..)` inside a loop, so it would be used again on the \
             next iteration",
            "heap",
        ),
        covered(
            "u25b_partial_take_across_iterations.vyrn",
            "25",
            "`er.node` is consumed by `consume` inside a loop, so it would be used again on \
             the next iteration",
            "spelling",
        ),
    ]
}

/// Each is refused in the table's words, and by the kernel: `VYRN_NO_KERNEL=1`
/// accepts it.
#[test]
fn the_licence_is_per_program_and_these_are_the_counterexamples() {
    let mut bad: Vec<String> = Vec::new();
    for u in counterexamples() {
        let (ok, text) = refusal_in(unlicensed_dir(), u.file, false);
        if ok {
            bad.push(format!("{}: it is accepted", u.file));
            continue;
        }
        let (_, msg) = split_head(&text);
        let first = msg.lines().next().unwrap_or_default();
        if first != u.says {
            bad.push(format!(
                "{} (row {}): it said `{first}` and the table says `{}`",
                u.file, u.row, u.says
            ));
            continue;
        }
        let (kok, _) = refusal_in(unlicensed_dir(), u.file, true);
        if !kok {
            bad.push(format!(
                "{} (row {}, found by {}): the sentence is supposed to be the kernel's, and \
                 standing the kernel aside still refused it",
                u.file, u.row, u.why
            ));
        }
    }
    assert!(bad.is_empty(), "the licence has moved: {}", bad.join("; "));
}

/// Rule 2 (census rows 01, 02, 03, 27, 34): a borrow may not be put anywhere
/// that outlives the call. The destination shapes the sentence, so each case
/// names a destination. The needles carry the `fix:` lines and read the whole
/// standard error, because the menu is part of what the reader gets.
#[test]
fn the_shapes_rule_twos_unit_tests_pinned_are_still_refused() {
    const END: &str = " fn main() -> Int64 { return 0 }";
    const BAG: &str = "type Bag = { a: String } \
                       fn make() -> Bag { return Bag { a: \"x\" + \"y\" } } ";
    let cases: &[(&str, Vec<&str>, Vec<&str>, String)] = &[
        (
            "an export stores into module state",
            vec![
                "`arg` may not be stored into module state `kept`: it is a `read` parameter",
                "fix: `arg.copy()`: an `export extern fn` may not take ownership",
            ],
            // An export may not take a String its JS caller releases, so the
            // menu does not offer `consume`.
            vec!["consume"],
            format!("let mut kept = \"x\" export extern fn set(arg: String) {{ kept = arg }}{END}"),
        ),
        (
            "a record literals field",
            vec![
                "`x` may not be stored into the field `R.s`: it is a `read` parameter",
                "fix: declare the parameter `x: consume ..` if this function should own it",
                "fix: `x.copy()` if both sides need a value",
            ],
            vec![],
            format!(
                "type R = {{ s: String }} \
                 fn keep(x: String) -> R {{ return R {{ s: x }} }}{END}"
            ),
        ),
        (
            "a lambda parameter",
            vec![
                "`s` may not be passed to a `consume` parameter via `take(..)`: it is a `read` \
                 parameter",
                "fix: `s.copy()` if both sides need a value",
                "fix: a named function with `s: consume ..`, called directly, if it should own it",
            ],
            // A lambda has no spelling for a `consume` parameter.
            vec!["declare the parameter"],
            format!(
                "fn take(s: consume String) -> Int64 {{ return s.byteLength }} \
                 fn go() -> Int64 {{ let g: fn(String) -> Int64 = s -> take(s) \
                 return g(\"a\" + \"b\") }}{END}"
            ),
        ),
        (
            "a stored loop variable",
            vec![
                "`x` may not be stored into `push(..)`: it is a loop variable",
                "fix: `for x in consume xs` if the loop should take the elements",
                "fix: `x.copy()` if both sides need a value",
            ],
            vec![],
            format!(
                "fn go(xs: Array<String>) -> Int64 {{ let mut out: Array<String> = [] \
                 for x in xs {{ out.push(x) }} return out.length }}{END}"
            ),
        ),
        (
            "a loop over an element read",
            // The container still owns an element read, so the loop borrows.
            vec![
                "`x` may not be stored into `push(..)`: it is a loop variable",
                "fix: `x.copy()` if both sides need a value",
            ],
            vec![],
            format!(
                "fn go(xs: Array<Array<String>>) -> Int64 {{ let mut out: Array<String> = [] \
                 for x in xs[0] {{ out.push(x) }} return out.length }}{END}"
            ),
        ),
        (
            "a map key read inline",
            vec![
                "`ks[0]` may not be stored into `m`: it is a `read` parameter",
                "fix: `ks[0].copy()` if both sides need a value",
            ],
            vec![],
            format!(
                "fn build(ks: Array<String>) -> Map<String, Int64> \
                 {{ let mut m: Map<String, Int64> = [:] m[ks[0]] = 1 return m }}{END}"
            ),
        ),
        (
            "a map key that is a loop variable",
            vec!["`k` may not be stored into `m`: it is a loop variable"],
            vec![],
            format!(
                "fn build(ks: Array<String>) -> Map<String, Int64> \
                 {{ let mut m: Map<String, Int64> = [:] \
                 for k in ks {{ m[k] = 1 }} return m }}{END}"
            ),
        ),
        (
            "a stream producer",
            vec!["`xs` may not be stored into `fromArray(..)`: it is a `read` parameter"],
            vec![],
            format!("import {{ fromArray }} from \"std/stream\"\nfn mk(xs: Array<Int64>) -> Stream<Int64> {{ return fromArray(xs) }}{END}"),
        ),
        (
            "a projection whose root this frame owns",
            vec![
                "`d.a` may not be stored into `push(..)`: it is read out of a place that owns it",
                "fix: `consume d.a` if `d` should give it up",
            ],
            vec![],
            format!(
                "{BAG} fn go() -> Int64 {{ let d = make() let mut o: Array<String> = [] \
                 o.push(d.a) return o.length }}{END}"
            ),
        ),
        (
            "a projection of a read parameter",
            vec!["`d.a` may not be stored into `push(..)`: it is a `read` parameter"],
            // A borrowed root has no take, so the menu must not name one.
            vec!["`consume d.a`"],
            format!(
                "type Bag = {{ a: String }} \
                 fn go(d: read Bag) -> Int64 {{ let mut o: Array<String> = [] \
                 o.push(d.a) return o.length }}{END}"
            ),
        ),
    ];
    let dir = common::scratch("rule-two-shapes");
    let mut bad: Vec<String> = Vec::new();
    for (what, needles, absent, src) in cases {
        let name = format!("{}.vyrn", what.replace(' ', "_"));
        std::fs::write(dir.join(&name), src).expect("write the program");
        let (ok, text) = whole_refusal_in(dir.to_path_buf(), &name, false);
        if ok {
            bad.push(format!("{what}: accepted"));
            continue;
        }
        for needle in needles {
            if !text.contains(needle) {
                bad.push(format!("{what}: wanted `{needle}`, got {text}"));
            }
        }
        for needle in absent {
            if text.contains(needle) {
                bad.push(format!("{what}: still offers `{needle}`, got {text}"));
            }
        }
        // The kernel refuses it, so standing the kernel aside accepts it.
        let (kok, _) = whole_refusal_in(dir.to_path_buf(), &name, true);
        if !kok {
            bad.push(format!("{what}: it is not the kernel that refuses it"));
        }
    }
    assert!(
        bad.is_empty(),
        "rule 2 no longer refuses:\n  {}",
        bad.join("\n  ")
    );
}

/// Rule 3 (census row 17): a return is owned. The kernel states it at one exit,
/// because the core carries the exit into `if` and `match` arms. The needle is
/// the whole first line, since the wording is what is pinned.
#[test]
fn the_shapes_rule_threes_unit_tests_pinned_are_still_refused() {
    const TAG: &str =
        "type Word = { value: String } type Num = { value: Int64 } type Tag = Word | Num \
                       let mut tag: Tag = Word(\"w\") ";
    const END: &str = " fn main() -> Int64 { return 0 }";
    let cases: &[(&str, &str, String)] = &[
        (
            "a whole read parameter",
            "`s` may not be returned: it is a `read` parameter, and a return is owned",
            format!("fn id(s: String) -> String {{ return s }}{END}"),
        ),
        (
            "a loop variable",
            "`x` may not be returned: it is a loop variable, and a return is owned",
            format!(
                "fn first(xs: Array<String>) -> String \
                 {{ for x in xs {{ return x }} return \"\" }}{END}"
            ),
        ),
        (
            "a name bound to a field",
            "`t` may not be returned: it is a second name for the `read` parameter `r`, \
             and a return is owned",
            format!(
                "type R = {{ s: String }} \
                 fn get(r: R) -> String {{ let t = r.s return t }}{END}"
            ),
        ),
        (
            "module state",
            "`title` may not be returned: it is module state, which nothing may take, \
             and a return is owned",
            format!("let mut title = \"x\" fn get() -> String {{ return title }}{END}"),
        ),
        (
            "a field of module state",
            "`r.s` may not be returned: it is module state, which nothing may take, \
             and a return is owned",
            format!(
                "type R = {{ s: String }} let mut r = R {{ s: \"x\" }} \
                 fn get() -> String {{ return r.s }}{END}"
            ),
        ),
        (
            "a record of module state",
            "`r` may not be returned: it is module state, which nothing may take, \
             and a return is owned",
            format!(
                "type R = {{ s: String }} let mut r = R {{ s: \"x\" }} \
                 fn get() -> R {{ return r }}{END}"
            ),
        ),
        (
            "an arm binder",
            "`s` may not be returned: it is read out of a place that owns it, \
             and a return is owned",
            format!(
                "{TAG} fn text() -> String \
                 {{ return match tag {{ Word(s) => s, Num(n) => \"num\", }} }}{END}"
            ),
        ),
        // The three spellings an export refuses. None may offer
        // ``declare the parameter `q: consume ..` ``, which the compiler refuses
        // at an export's signature.
        (
            "an export returns a read parameter",
            "`q` may not be returned from an exported function: it is a `read` parameter, \
             and the JS caller releases what it is handed",
            format!("export extern fn plain(q: String) -> String {{ return q }}{END}"),
        ),
        (
            "an export returns a projection",
            "`d.s` may not be returned from an exported function: it is read out of a place \
             that owns it, and the JS caller releases what it is handed",
            format!(
                "type D = {{ s: String }} \
                 export extern fn field(q: String) -> String \
                 {{ let d = D {{ s: q.copy() }} return d.s }}{END}"
            ),
        ),
        (
            "an export returns an if arm",
            "`q` may not be returned from an exported function: it is a `read` parameter, \
             and the JS caller releases what it is handed",
            format!(
                "export extern fn pick(p: String, q: String) -> String \
                 {{ return if p == \"\" {{ q }} else {{ p }} }}{END}"
            ),
        ),
        (
            "an export returns a match arm",
            "`s` may not be returned from an exported function: it is read out of a place \
             that owns it, and the JS caller releases what it is handed",
            format!(
                "{TAG} export extern fn text() -> String \
                 {{ return match tag {{ Word(s) => s, Num(n) => \"num\", }} }}{END}"
            ),
        ),
    ];
    let dir = common::scratch("rule-three-shapes");
    let mut bad: Vec<String> = Vec::new();
    for (what, says, src) in cases {
        let name = format!("{}.vyrn", what.replace(' ', "_"));
        std::fs::write(dir.join(&name), src).expect("write the program");
        let (ok, text) = refusal_in(dir.to_path_buf(), &name, false);
        if ok {
            bad.push(format!("{what}: accepted"));
            continue;
        }
        let (_, msg) = split_head(&text);
        let first = msg.lines().next().unwrap_or_default();
        if first != *says {
            bad.push(format!("{what}: said `{first}`"));
            continue;
        }
        // Standing the kernel aside accepts it, so the sentence is the kernel's.
        let (kok, _) = refusal_in(dir.to_path_buf(), &name, true);
        if !kok {
            bad.push(format!("{what}: it is not the kernel that refuses it"));
        }
    }
    assert!(
        bad.is_empty(),
        "rule 3 no longer refuses:\n  {}",
        bad.join("\n  ")
    );
}

#[test]
fn the_counterexamples_cover_their_directory() {
    let mut on_disk: Vec<String> = std::fs::read_dir(unlicensed_dir())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().to_string()))
        .filter(|f| f.ends_with(".vyrn"))
        .collect();
    on_disk.sort();
    let mut listed: Vec<String> = counterexamples()
        .iter()
        .map(|u| u.file.to_string())
        .collect();
    listed.sort();
    assert_eq!(
        on_disk, listed,
        "a program with no row, or a row with no program"
    );
}

/// A borrow wrapped into a constructor or aggregate, and the sentence that
/// refuses it. The kernel refuses every such shape, so no call-graph closure
/// of lending functions or retaining positions is needed. If a row stops being
/// refused, that closure is needed.
struct Wrapped {
    stem: &'static str,
    /// Which call-graph set the shape would seed: lending, retains, or both.
    seeds: &'static str,
    source: &'static str,
    says: &'static str,
}

fn wrapped_lends() -> Vec<Wrapped> {
    vec![
        // `std/html`'s `attrKey`: a payload borrow wrapped into `Some(..)` and
        // stored in a local.
        Wrapped {
            stem: "attrkey",
            seeds: "lending",
            source: "type Key = { value: String }\ntype Pair = { first: String, second: String } type Attr = Key | Pair\n\n\
                     fn attrKey(xs: Array<Attr>) -> Option<String> {\n\
                     \x20 let mut found: Option<String> = None\n\
                     \x20 for a in xs {\n\
                     \x20   found = match a {\n\
                     \x20     Key(k) => Some(k),\n\
                     \x20     Pair(k, v) => None,\n\
                     \x20   }\n\
                     \x20 }\n\
                     \x20 return found\n}\n\n\
                     fn main() -> Int64 {\n\
                     \x20 let xs: Array<Attr> = [Key(\"a\" + \"b\")]\n\
                     \x20 match attrKey(xs) { Some(s) => print(s), None => print(\"none\") }\n\
                     \x20 return 0\n}\nimport { print } from \"std/io\"\n",
            says: "`k` may not be put into `Some(..)`: it is read out of a place that owns it",
        },
        // The same wrap at the `return` itself, over a loop element.
        Wrapped {
            stem: "firstkey",
            seeds: "lending",
            source: "type Key = { value: String } type Pair = { first: String, second: String } type Attr = Key | Pair\n\n\
                     fn firstKey(xs: Array<Attr>) -> Option<String> {\n\
                     \x20 for a in xs {\n\
                     \x20   return match a {\n\
                     \x20     Key(k) => Some(k),\n\
                     \x20     Pair(k, v) => None,\n\
                     \x20   }\n\
                     \x20 }\n\
                     \x20 return None\n}\n\n\
                     fn main() -> Int64 {\n\
                     \x20 let xs: Array<Attr> = [Key(\"a\" + \"b\")]\n\
                     \x20 match firstKey(xs) { Some(s) => print(s), None => print(\"n\") }\n\
                     \x20 return 0\n}\nimport { print } from \"std/io\"\n",
            says: "`k` may not be put into `Some(..)`: it is read out of a place that owns it",
        },
        // A `read` parameter's field, wrapped in a constructor at the return:
        // it seeds both sets.
        Wrapped {
            stem: "fieldwrap",
            seeds: "lending and retains",
            source: "type Pack = { j: String }\n\n\
                     fn f1(p: Pack) -> Option<String> {\n\
                     \x20 return Some(p.j)\n}\n\n\
                     fn main() -> Int64 {\n\
                     \x20 let p = Pack { j: \"a\" + \"b\" }\n\
                     \x20 match f1(p) { Some(s) => print(s), None => print(\"n\") }\n\
                     \x20 return 0\n}\nimport { print } from \"std/io\"\n",
            says: "`p.j` may not be put into `Some(..)`: it is a `read` parameter",
        },
        // A struct literal at the return.
        Wrapped {
            stem: "structwrap",
            seeds: "lending and retains",
            source: "type Pack = { j: String }\ntype Wrap = { s: String }\n\n\
                     fn f2(p: Pack) -> Wrap {\n\
                     \x20 return Wrap { s: p.j }\n}\n\n\
                     fn main() -> Int64 {\n\
                     \x20 let p = Pack { j: \"a\" + \"b\" }\n\
                     \x20 let w = f2(p)\n\
                     \x20 print(w.s)\n\
                     \x20 return 0\n}\nimport { print } from \"std/io\"\n",
            says: "`p.j` may not be stored into the field `Wrap.s`: it is a `read` parameter",
        },
        // Through an `if` arm.
        Wrapped {
            stem: "ifwrap",
            seeds: "lending and retains",
            source: "type Pack = { j: String }\n\n\
                     fn f3(p: Pack, c: Bool) -> Option<String> {\n\
                     \x20 return if c { Some(p.j) } else { None }\n}\n\n\
                     fn main() -> Int64 {\n\
                     \x20 let p = Pack { j: \"a\" + \"b\" }\n\
                     \x20 match f3(p, true) { Some(s) => print(s), None => print(\"n\") }\n\
                     \x20 return 0\n}\nimport { print } from \"std/io\"\n",
            says: "`p.j` may not be put into `Some(..)`: it is a `read` parameter",
        },
        // A projection of a locally built record.
        Wrapped {
            stem: "localfield",
            seeds: "lending",
            source: "type Doc = { title: String, body: String }\n\n\
                     fn pick() -> Option<String> {\n\
                     \x20 let d = Doc { title: \"a\" + \"b\", body: \"c\" + \"d\" }\n\
                     \x20 return Some(d.title)\n}\n\n\
                     fn main() -> Int64 {\n\
                     \x20 match pick() { Some(s) => print(s), None => print(\"n\") }\n\
                     \x20 return 0\n}\nimport { print } from \"std/io\"\n",
            says: "`d.title` may not be put into `Some(..)`: it is read out of a place that owns it",
        },
        // The same, stored into a local aggregate rather than returned.
        Wrapped {
            stem: "localstore",
            seeds: "lending",
            source: "type Doc = { title: String, body: String }\ntype Box = { v: String }\n\n\
                     fn pick() -> Box {\n\
                     \x20 let d = Doc { title: \"a\" + \"b\", body: \"c\" + \"d\" }\n\
                     \x20 let b = Box { v: d.title }\n\
                     \x20 return b\n}\n\n\
                     fn main() -> Int64 {\n\
                     \x20 let b = pick()\n\
                     \x20 print(b.v)\n\
                     \x20 return 0\n}\nimport { print } from \"std/io\"\n",
            says: "`d.title` may not be stored into the field `Box.v`: it is read out of a place that owns it",
        },
        // A payload binder handed straight back into its own constructor.
        Wrapped {
            stem: "rewrap",
            seeds: "lending",
            source: "type One = { value: Array<String> } type Nil = {} type Bag = One | Nil\n\n\
                     fn take(b: Bag) -> Bag {\n\
                     \x20 return match b {\n\
                     \x20   One(xs) => One(xs),\n\
                     \x20   Nil => Nil,\n\
                     \x20 }\n}\n\n\
                     fn main() -> Int64 {\n\
                     \x20 let b = One([\"a\" + \"b\"])\n\
                     \x20 match take(b) { One(xs) => print(\"\\{xs.length}\"), Nil => print(\"n\") }\n\
                     \x20 return 0\n}\nimport { print } from \"std/io\"\n",
            says: "`xs` may not be put into `One(..)`: it is a second name for the `read` parameter `b`",
        },
        // An array literal.
        Wrapped {
            stem: "arraywrap",
            seeds: "retains",
            source: "type Pack = { j: String }\n\n\
                     fn wrap(p: Pack) -> Array<String> {\n\
                     \x20 return [p.j]\n}\n\n\
                     fn main() -> Int64 {\n\
                     \x20 let p = Pack { j: \"a\" + \"b\" }\n\
                     \x20 let a = wrap(p)\n\
                     \x20 print(\"\\{a.length}\")\n\
                     \x20 return 0\n}\nimport { print } from \"std/io\"\n",
            says: "`p.j` may not be stored into the literal: it is a `read` parameter",
        },
        // A doubly wrapped borrow is refused at the inner constructor.
        Wrapped {
            stem: "nestwrap",
            seeds: "lending and retains",
            source: "type Pack = { j: String }

                     fn f4(p: Pack) -> Option<Option<String>> {
                       return Some(Some(p.j))
}

                     fn main() -> Int64 {
                       let p = Pack { j: \"a\" + \"b\" }
                       match f4(p) { Some(o) => print(\"s\"), None => print(\"n\") }
                       return 0
}
import { print } from \"std/io\"\n",
            says: "`p.j` may not be put into `Some(..)`: it is a `read` parameter",
        },
        // A generic container's field, whose type is a parameter.
        Wrapped {
            stem: "genericfield",
            seeds: "neither, and it is refused all the same",
            source: "type Cell<T> = { v: T }\n\n\
                     fn get<T>(c: Cell<T>) -> Option<T> {\n\
                     \x20 return Some(c.v)\n}\n\n\
                     fn main() -> Int64 {\n\
                     \x20 let c = Cell { v: \"a\" + \"b\" }\n\
                     \x20 match get(c) { Some(s) => print(s), None => print(\"n\") }\n\
                     \x20 return 0\n}\nimport { print } from \"std/io\"\n",
            says: "`c.v` may not be put into `Some(..)`: it is a `read` parameter",
        },
    ]
}

#[test]
fn a_lend_through_a_wrapper_is_refused_and_the_kernel_is_what_refuses_it() {
    let root = std::env::temp_dir().join(format!("vyrn-wrapped-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    for w in wrapped_lends() {
        let file = format!("{}.vyrn", w.stem);
        std::fs::write(root.join(&file), w.source).unwrap();
        let (ok, err) = refusal_in(root.clone(), &file, false);
        assert!(!ok, "{} ({}) is accepted:\n{err}", w.stem, w.seeds);
        assert_eq!(split_head(&err).1, w.says, "{} ({})", w.stem, w.seeds);
        let (ok, _) = refusal_in(root.clone(), &file, true);
        assert!(
            ok,
            "{} ({}) is refused with the kernel aside, so the door is not the kernel's",
            w.stem, w.seeds
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// Census rows 22, 23 and 24, as shapes: a drop after a partial take, a
/// `modify` borrow read again in the same call, a stored closure's capture.
/// Each runs twice, as a census row does.
#[test]
fn the_shapes_the_last_three_rules_unit_tests_pinned_are_still_refused() {
    const END: &str = " fn main() -> Int64 { return 0 }";
    // The flag is who states it: `true` for the kernel, `false` for the checker.
    let cases: &[(&str, &str, bool, String)] = &[
        (
            "a drop after a partial take",
            "`t` may not be dropped: `t.name` was taken out of it on line 1, and `drop` \
             releases the whole binding",
            true,
            format!(
                "type T = {{ id: Int64, name: String }} \
                 impl Owned for T {{ fn release(consume self) \
                 {{ let a = consume self.name drop a }} }} \
                 fn go() -> Int64 {{ let t = T {{ id: 1, name: \"n\" }} \
                 let n = consume t.name drop n drop t return 0 }}{END}"
            ),
        ),
        (
            "a modify borrow read again in the same call",
            "`xs` is passed to `f` as `modify` and read again in the same call: a `modify` \
             borrow is exclusive",
            true,
            format!(
                "fn f(a: modify Array<Int64>, b: Array<Int64>) -> Int64 {{ return a.length }} \
                 fn go() -> Int64 {{ let mut xs: Array<Int64> = [] return f(xs, xs) }}{END}"
            ),
        ),
        (
            "a modify receiver read again in the same call",
            "`t` is passed to `merge` as `modify` and read again in the same call: a `modify` \
             borrow is exclusive",
            true,
            format!(
                "type T = {{ n: Int64 }} \
                 protocol Merging {{ fn merge(modify self, other: T) -> Unit }} \
                 impl Merging for T {{ fn merge(modify self, other: T) -> Unit \
                 {{ self.n = self.n + other.n }} }} \
                 fn go() -> Int64 {{ let mut t = T {{ n: 1 }} t.merge(t) return 0 }}{END}"
            ),
        ),
        (
            "a stored closure captures a borrow",
            "`s` may not be captured by a closure that outlives this call: it is a `read` \
             parameter",
            true,
            format!(
                "fn go(s: String) -> Int64 \
                 {{ let f: fn(Int64) -> Int64 = n -> n + s.trim().byteLength \
                 return f(1) }}{END}"
            ),
        ),
        (
            "a closure at a consume fn parameter captures a borrow",
            "`q` may not be captured by a closure that outlives this call: it is a `read` \
             parameter",
            true,
            format!(
                "fn reg(f: consume fn(Int64) -> Int64) -> Int64 {{ return f(0) }} \
                 fn go(q: read String) -> Int64 {{ return reg(n -> n + q.trim().byteLength) }}{END}"
            ),
        ),
    ];
    let dir = common::scratch("last-three-shapes");
    let mut bad: Vec<String> = Vec::new();
    for (what, says, by_kernel, src) in cases {
        let name = format!("{}.vyrn", what.replace(' ', "_"));
        std::fs::write(dir.join(&name), src).expect("write the program");
        let (ok, text) = refusal_in(dir.to_path_buf(), &name, false);
        if ok {
            bad.push(format!("{what}: accepted"));
            continue;
        }
        let (_, msg) = split_head(&text);
        let first = msg.lines().next().unwrap_or_default();
        if first != *says {
            bad.push(format!("{what}: said `{first}`"));
            continue;
        }
        // With the kernel aside, its rows are accepted and the checker's rows
        // say the same sentence.
        let (kok, ktext) = refusal_in(dir.to_path_buf(), &name, true);
        if *by_kernel && !kok {
            bad.push(format!("{what}: it is not the kernel that refuses it"));
        }
        if !*by_kernel && (kok || ktext != text) {
            bad.push(format!("{what}: the checker's sentence did not survive"));
        }
    }
    assert!(
        bad.is_empty(),
        "a rule the last three shapes pin no longer refuses:\n  {}",
        bad.join("\n  ")
    );
}

/// A `for` reads its container through a borrow from its head to its end, so a
/// store over the container inside the body is refused. Accepted, the store
/// would free the buffer the loop still reads. A `modify` argument over the
/// container ends the borrow too. `run` and `build` must both refuse
/// before running. A `consume` of the container is the loop rule's.
#[test]
fn a_store_over_the_container_a_for_walks_is_refused() {
    let cases: &[(&str, &str)] = &[
        (
            "a store over the name",
            "fn main() -> Int64 {\n  let mut ys: Array<Int64> = [1, 2, 3]\n  let mut s = 0\n  \
             for y in ys {\n    ys = []\n    let zs: Array<Int64> = [100, 200, 300]\n    \
             s = s + y + zs.length - 3\n  }\n  print(s.toString())\n  return 0\n}\nimport { print } from \"std/io\"\n",
        ),
        (
            "a push onto the name",
            "fn main() -> Int64 {\n  let mut ys: Array<Int64> = [1, 2]\n  let mut s = 0\n  \
             for y in ys {\n    ys.push(y)\n    s = s + y\n  }\n  return s\n}\n",
        ),
        (
            "a modify argument of the name",
            "fn grow(xs: modify Array<Int64>) { xs = [9, 9, 9] }\n\
             fn main() -> Int64 {\n  let mut ys: Array<Int64> = [1, 2, 3]\n  let mut s = 0\n  \
             for y in ys {\n    grow(ys)\n    s = s + y\n  }\n  return s\n}\n",
        ),
    ];
    let dir = common::scratch("for-container-store");
    let mut bad: Vec<String> = Vec::new();
    for (what, src) in cases {
        let name = format!("{}.vyrn", what.replace(' ', "_"));
        std::fs::write(dir.join(&name), src).expect("write the program");
        let (ok, text) = refusal_in(dir.to_path_buf(), &name, false);
        let want = "`ys` is written here while `ys` still reads out of it";
        if ok || !text.lines().next().is_some_and(|l| l.ends_with(want)) {
            bad.push(format!("{what}: `check` said {text}"));
        }
        for engine in [&["run"][..], &["build"][..]] {
            let out = vyrn()
                .current_dir(&dir)
                .args(engine)
                .arg(&name)
                .args(if engine[0] == "build" {
                    &["-o", "never"][..]
                } else {
                    &[]
                })
                .output()
                .expect("vyrn");
            let err = String::from_utf8_lossy(&out.stderr);
            if out.status.success() || !out.stdout.is_empty() || !err.contains(want) {
                bad.push(format!("{what}: `{}` ran or said {err}", engine[0]));
            }
        }
    }
    // The way out the menu names: the loop walks a copy of its own.
    let fixed = cases[0].1.replace("for y in ys {", "for y in ys.copy() {");
    std::fs::write(dir.join("copy.vyrn"), common::with_imports(&fixed)).expect("write the program");
    let out = vyrn()
        .current_dir(&dir)
        .args(["run", "copy.vyrn"])
        .output()
        .expect("vyrn run");
    if String::from_utf8_lossy(&out.stdout).trim() != "6" {
        bad.push(format!(
            "the copy printed {:?}",
            String::from_utf8_lossy(&out.stdout)
        ));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n  "));
}

/// A take of a name ends every alias that reads out of it, as a drop does.
/// After `let xs = b.items`, a `consume` of `b` or a move into
/// another name lets the new owner free the buffer `xs` still reads.
#[test]
fn a_take_of_the_place_a_read_binding_reads_is_refused() {
    let head = "type Bag = { items: Array<Int64>, n: Int64 }\n\
                fn eat(b: consume Bag) -> Int64 { return b.n }\n";
    let cases: &[(&str, &str)] = &[
        ("a consume argument", "let k = eat(b)\n  print(xs[0] + k)"),
        ("a move", "let c = b\n  print(xs[0] + c.n)"),
    ];
    let dir = common::scratch("alias-take");
    let want = "`b` is written here while `xs` still reads out of it";
    let mut bad: Vec<String> = Vec::new();
    for (what, tail) in cases {
        let src = format!(
            "{head}fn main() -> Int64 {{\n  let b = Bag {{ items: [1, 2, 3], n: 3 }}\n  \
             let xs = b.items\n  {tail}\n  return 0\n}}\n"
        );
        let name = format!("{}.vyrn", what.replace(' ', "_"));
        std::fs::write(dir.join(&name), common::with_imports(&src)).expect("write the program");
        let (ok, text) = refusal_in(dir.to_path_buf(), &name, false);
        if ok || !text.lines().next().is_some_and(|l| l.ends_with(want)) {
            bad.push(format!("{what}: `check` said {text}"));
        }
        let out = vyrn()
            .current_dir(&dir)
            .args(["run", &name])
            .output()
            .expect("vyrn run");
        if out.status.success() || !out.stdout.is_empty() {
            bad.push(format!("{what}: `run` ran"));
        }
    }
    // The way out the menu names: `xs` is a value of its own.
    let fixed = format!(
        "{head}fn main() -> Int64 {{\n  let b = Bag {{ items: [1, 2, 3], n: 3 }}\n  \
         let xs = b.items.copy()\n  let k = eat(b)\n  print(xs[0] + k)\n  return 0\n}}\n"
    );
    std::fs::write(dir.join("copy.vyrn"), common::with_imports(&fixed)).expect("write the program");
    let out = vyrn()
        .current_dir(&dir)
        .args(["run", "copy.vyrn"])
        .output()
        .expect("vyrn run");
    if String::from_utf8_lossy(&out.stdout).trim() != "4" {
        bad.push(format!(
            "the copy printed {:?}",
            String::from_utf8_lossy(&out.stdout)
        ));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n  "));
}

/// A `modify` argument ends every borrow that reads what it names,
/// as a `for` does for its container: `reset(b)` may store over the buffer `xs`
/// reads. `run` and `build` must both refuse before running.
#[test]
fn a_modify_of_the_place_a_read_binding_reads_is_refused() {
    let src = "type Bag = { items: Array<Int64>, n: Int64 }\n\
               fn reset(b: modify Bag) { b.items = [9, 9, 9] }\n\
               fn main() -> Int64 {\n  let mut b = Bag { items: [1, 2, 3], n: 3 }\n  \
               let xs = b.items\n  reset(b)\n  print(xs[0])\n  return 0\n}\nimport { print } from \"std/io\"\n";
    let dir = common::scratch("alias-modify");
    let want = "`b` is written here while `xs` still reads out of it";
    let mut bad: Vec<String> = Vec::new();
    std::fs::write(dir.join("modify.vyrn"), src).expect("write the program");
    let (ok, text) = refusal_in(dir.to_path_buf(), "modify.vyrn", false);
    if ok || !text.lines().next().is_some_and(|l| l.ends_with(want)) {
        bad.push(format!("`check` said {text}"));
    }
    for engine in [
        &["run", "modify.vyrn"][..],
        &["build", "modify.vyrn", "-o", "never"][..],
    ] {
        let out = vyrn()
            .current_dir(&dir)
            .args(engine)
            .output()
            .expect("vyrn");
        let err = String::from_utf8_lossy(&out.stderr);
        if out.status.success() || !out.stdout.is_empty() || !err.contains(want) {
            bad.push(format!("`{}` ran or said {err}", engine[0]));
        }
    }
    // The way out the menu names: `xs` is a value of its own.
    let fixed = src.replace("let xs = b.items\n", "let xs = b.items.copy()\n");
    std::fs::write(dir.join("copy.vyrn"), common::with_imports(&fixed)).expect("write the program");
    let out = vyrn()
        .current_dir(&dir)
        .args(["run", "copy.vyrn"])
        .output()
        .expect("vyrn run");
    if String::from_utf8_lossy(&out.stdout).trim() != "1" {
        bad.push(format!(
            "the copy printed {:?}",
            String::from_utf8_lossy(&out.stdout)
        ));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n  "));
}

/// A call through a `fn` value reads the value: a `modify` of the
/// root it was read out of ends that borrow, so the call after it is refused.
/// Accepted, the call would go through the field's address and run the
/// replacement.
#[test]
fn a_call_through_a_fn_value_after_a_modify_of_its_root_is_refused() {
    let src = "type H = { f: fn(Int64) -> Int64, n: Int64 }
               fn inc(x: Int64) -> Int64 { return x + 1 }
               fn dbl(x: Int64) -> Int64 { return x * 2 }
               fn swap(h: modify H) { h.f = dbl }
               fn main() -> Int64 {
  let mut h = H { f: inc, n: 1 }
                 let g = h.f
  swap(h)
  print(g(5))
  return 0
}
import { print } from \"std/io\"\n";
    let dir = common::scratch("fnval-modify");
    let want = "`h` is written here while `g` still reads out of it";
    let mut bad: Vec<String> = Vec::new();
    std::fs::write(dir.join("modify.vyrn"), src).expect("write the program");
    let (ok, text) = refusal_in(dir.to_path_buf(), "modify.vyrn", false);
    if ok || !text.lines().next().is_some_and(|l| l.ends_with(want)) {
        bad.push(format!("`check` said {text}"));
    }
    let out = vyrn()
        .current_dir(&dir)
        .args(["run", "modify.vyrn"])
        .output()
        .expect("vyrn run");
    let err = String::from_utf8_lossy(&out.stderr);
    if out.status.success() || !out.stdout.is_empty() || !err.contains(want) {
        bad.push(format!("`run` ran or said {err}"));
    }
    // The way out the menu names: `g` is a value of its own, the one `inc`.
    let fixed = src.replace(
        "let g = h.f
",
        "let g = h.f.copy()
",
    );
    std::fs::write(dir.join("copy.vyrn"), common::with_imports(&fixed)).expect("write the program");
    let out = vyrn()
        .current_dir(&dir)
        .args(["run", "copy.vyrn"])
        .output()
        .expect("vyrn run");
    if String::from_utf8_lossy(&out.stdout).trim() != "6" {
        bad.push(format!(
            "the copy printed {:?}",
            String::from_utf8_lossy(&out.stdout)
        ));
    }
    assert!(
        bad.is_empty(),
        "{}",
        bad.join(
            "
  "
        )
    );
}

/// A payload binder reads out of the scrutinee for the arm's extent, whoever
/// owns the scrutinee: a store or a `modify` argument that writes the
/// scrutinee while the binder lives is refused, heap or not. The emitter holds
/// the binder as the payload's address, so a heapless payload would see the
/// write.
#[test]
fn a_write_to_the_scrutinee_a_payload_binder_reads_is_refused() {
    let cases = [
        (
            "store",
            "fn main() -> Int64 {\n  let mut o: Option<Array<Int64>> = Some([1, 2, 3])\n  \
             let mut t = 0\n  match o {\n    Some(xs) => {\n      o = Some([7, 8, 9, 10])\n      \
             t = xs[0] + xs.length\n    }\n    None => {}\n  }\n  print(t)\n  return 0\n}\nimport { print } from \"std/io\"\n",
            "`o` is written here while `xs` still reads out of it",
            "match o {",
            "match o.copy() {",
            "4",
        ),
        (
            "modify",
            "type P = { x: Int64, y: Int64 }\n\
             fn reset(o: modify Option<P>) { o = Some(P { x: 50, y: 0 }) }\n\
             fn main() -> Int64 {\n  let mut o: Option<P> = Some(P { x: 1, y: 0 })\n  \
             let mut t = 0\n  if let Some(p) = o {\n    reset(o)\n    t = p.x\n  }\n  \
             if let Some(q) = o { t = t + q.x * 100 }\n  print(t)\n  return 0\n}\nimport { print } from \"std/io\"\n",
            "`o` is written here while `p` still reads out of it",
            "if let Some(p) = o {",
            "if let Some(p) = o.copy() {",
            "5001",
        ),
    ];
    let dir = common::scratch("binder-write");
    let mut bad: Vec<String> = Vec::new();
    for (name, src, want, from, to, prints) in cases {
        let file = format!("{name}.vyrn");
        std::fs::write(dir.join(&file), src).expect("write the program");
        let (ok, text) = refusal_in(dir.to_path_buf(), &file, false);
        if ok || !text.lines().next().is_some_and(|l| l.ends_with(want)) {
            bad.push(format!("`check {file}` said {text}"));
        }
        let out = vyrn()
            .current_dir(&dir)
            .args(["run", &file])
            .output()
            .expect("vyrn");
        let err = String::from_utf8_lossy(&out.stderr);
        if out.status.success() || !out.stdout.is_empty() || !err.contains(want) {
            bad.push(format!("`run {file}` ran or said {err}"));
        }
        // The way out the menu names: the binder reads a value of its own.
        let copy = format!("{name}-copy.vyrn");
        std::fs::write(dir.join(&copy), src.replace(from, to)).expect("write the program");
        let out = vyrn()
            .current_dir(&dir)
            .args(["run", &copy])
            .output()
            .expect("vyrn run");
        if String::from_utf8_lossy(&out.stdout).trim() != prints {
            bad.push(format!(
                "`run {copy}` printed {:?}",
                String::from_utf8_lossy(&out.stdout)
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n  "));
}

/// A call whose callee stores into a global ends every borrow of that global,
/// by the effect judgment's write half; otherwise the borrow reads a
/// freed array. The fix names the `let` of the borrow, also where a `while`
/// walks it.
#[test]
fn a_call_that_writes_module_state_ends_its_borrows() {
    let src = "let mut xs: Array<Int64> = [1, 2, 3]\n\
               fn reset() { xs = [7, 8, 9, 10] }\n\
               fn main() -> Int64 {\n  let a = xs\n  reset()\n  print(a.length)\n  \
               print(a[0])\n  return 0\n}\nimport { print } from \"std/io\"\n";
    let want = "`xs` is written here while `a` still reads out of it";
    let dir = common::scratch("state-write");
    let mut bad: Vec<String> = Vec::new();
    std::fs::write(dir.join("state.vyrn"), src).expect("write the program");
    let (ok, text) = refusal_in(dir.to_path_buf(), "state.vyrn", false);
    if ok || !text.lines().next().is_some_and(|l| l.ends_with(want)) {
        bad.push(format!("`check state.vyrn` said {text}"));
    }
    // A `while` that walks `a` hoists no header the call writes: the fix
    // names the `let` on line 4, not the loop on line 6.
    let walked = "let mut xs: Array<Int64> = [1, 2, 3]\n\
                  fn reset() { xs = [7, 8, 9, 10] }\n\
                  fn main() -> Int64 {\n  let a = xs\n  let mut i = 0\n  \
                  while i < a.length {\n    reset()\n    print(a[i])\n    i = i + 1\n  }\n  \
                  return 0\n}\nimport { print } from \"std/io\"\n";
    std::fs::write(dir.join("walked.vyrn"), walked).expect("write the program");
    let out = vyrn()
        .current_dir(&dir)
        .args(["check", "walked.vyrn"])
        .output()
        .expect("vyrn check");
    let err = String::from_utf8_lossy(&out.stderr);
    if out.status.success()
        || !err.contains(want)
        || !err.contains("fix: `xs.copy()` on line 4,")
        || err.contains("on line 6,")
    {
        bad.push(format!("`check walked.vyrn` said {err}"));
    }
    let out = vyrn()
        .current_dir(&dir)
        .args(["run", "state.vyrn"])
        .output()
        .expect("vyrn");
    let err = String::from_utf8_lossy(&out.stderr);
    if out.status.success() || !out.stdout.is_empty() || !err.contains(want) {
        bad.push(format!("`run state.vyrn` ran or said {err}"));
    }
    // The way out the menu names: `a` is a value of its own.
    let copy = src.replace("let a = xs\n", "let a = xs.copy()\n");
    std::fs::write(dir.join("state-copy.vyrn"), copy).expect("write the program");
    let out = vyrn()
        .current_dir(&dir)
        .args(["run", "state-copy.vyrn"])
        .output()
        .expect("vyrn run");
    let got = String::from_utf8_lossy(&out.stdout);
    if got.split_whitespace().collect::<Vec<_>>() != ["3", "1"] {
        bad.push(format!("`run state-copy.vyrn` printed {got:?}"));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n  "));
}

/// A callee reads its arguments until it returns, so an argument that reads a
/// global the call stores into, by the effect judgment, is refused at the
/// call, as a `for` over the global is. Accepted, the callee would read the
/// array the store freed. The fix copies the argument, where there is one.
#[test]
fn an_argument_that_reads_a_global_the_call_writes_is_refused() {
    let push = "fn fill() {\n  let mut i = 0\n  while i < 100 {\n    g.push(i)\n    \
                i = i + 1\n  }\n}\n";
    let cases = [
        (
            "read",
            format!(
                "let mut g: Array<Int64> = [1, 2, 3]\n{push}\
                 fn f(xs: Array<Int64>) -> Int64 {{\n  fill()\n  return xs[0] + xs[2]\n}}\n\
                 fn main() -> Int64 {{\n  print(f(g))\n  return 0\n}}\nimport {{ print }} from \"std/io\"\n"
            ),
            "`g` is written here while `g` still reads out of it",
            Some(("f(g)", "f(g.copy())", "4")),
        ),
        (
            "binding",
            format!(
                "let mut g: Array<Int64> = [1, 2, 3]\n{push}\
                 fn f(xs: Array<Int64>) -> Int64 {{\n  fill()\n  return xs[0] + xs[2]\n}}\n\
                 fn main() -> Int64 {{\n  let a = g\n  print(f(a))\n  return 0\n}}\nimport {{ print }} from \"std/io\"\n"
            ),
            "`g` is written here while `a` still reads out of it",
            Some(("let a = g", "let a = g.copy()", "4")),
        ),
        (
            "field",
            "type R = { xs: Array<Int64>, n: Int64 }\n\
             let mut g: R = R { xs: [1, 2, 3], n: 3 }\n\
             fn grow() { g.xs = [4, 5, 6, 7] }\n\
             fn f(xs: Array<Int64>) -> Int64 {\n  grow()\n  return xs[0]\n}\n\
             fn main() -> Int64 {\n  print(f(g.xs))\n  return 0\n}\nimport { print } from \"std/io\"\n"
                .to_string(),
            "`g` is written here while `g.xs` still reads out of it",
            Some(("f(g.xs)", "f(g.xs.copy())", "1")),
        ),
        (
            "modify",
            format!(
                "let mut g: Array<Int64> = [1, 2, 3]\n{push}\
                 fn f(xs: modify Array<Int64>) {{\n  fill()\n  xs.push(9)\n}}\n\
                 fn main() -> Int64 {{\n  f(g)\n  print(g.length)\n  return 0\n}}\nimport {{ print }} from \"std/io\"\n"
            ),
            "`g` is written here while `g` still reads out of it",
            None,
        ),
        (
            "binder",
            "let mut pending: Map<String, fn(Int64)> = [:]\n\
             fn deliver(key: String, cb: fn(Int64), res: Int64) {\n  \
             pending.remove(key)\n  cb(res)\n}\n\
             fn main() -> Int64 {\n  let name = \"a\" + \"b\"\n  \
             pending[\"k\"] = x -> print(name + x.toString())\n  \
             match pending[\"k\"] {\n    Some(cb) => deliver(\"k\", cb, 7),\n    \
             None => {}\n  }\n  return 0\n}\nimport { print } from \"std/io\"\n"
                .to_string(),
            "`pending` is written here while `cb` still reads out of it",
            Some((
                "deliver(\"k\", cb, 7)",
                "deliver(\"k\", cb.copy(), 7)",
                "ab7",
            )),
        ),
    ];
    let dir = common::scratch("state-arg");
    let mut bad: Vec<String> = Vec::new();
    for (name, src, want, fix) in cases {
        let file = format!("{name}.vyrn");
        std::fs::write(dir.join(&file), &src).expect("write the program");
        let (ok, text) = refusal_in(dir.to_path_buf(), &file, false);
        if ok || !text.lines().next().is_some_and(|l| l.ends_with(want)) {
            bad.push(format!("`check {file}` said {text}"));
        }
        let out = vyrn()
            .current_dir(&dir)
            .args(["run", &file])
            .output()
            .expect("vyrn");
        let err = String::from_utf8_lossy(&out.stderr);
        if out.status.success() || !out.stdout.is_empty() || !err.contains(want) {
            bad.push(format!("`run {file}` ran or said {err}"));
        }
        let Some((from, to, prints)) = fix else {
            continue;
        };
        let copy = format!("{name}-copy.vyrn");
        std::fs::write(dir.join(&copy), src.replace(from, to)).expect("write the program");
        let out = vyrn()
            .current_dir(&dir)
            .args(["run", &copy])
            .output()
            .expect("vyrn run");
        if String::from_utf8_lossy(&out.stdout).trim() != prints {
            bad.push(format!(
                "`run {copy}` printed {:?}",
                String::from_utf8_lossy(&out.stdout)
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n  "));
}

/// A payload binder of a value whose type declares `release` is handed to a
/// `consume` parameter only in the module that declares the type, which takes
/// the value apart: the parts left are released one by one, clean under
/// `VYRN_LEAK_CHECK`. Another module may not, because the declared release
/// reads every payload; the hand-off would free it twice or leak the node.
#[test]
fn a_payload_of_a_type_that_declares_release_is_handed_on_only_at_home() {
    let src = "export type Elem = { export tag: String, export kids: Array<Int64> }\n\
               export type Text = { export value: String }\n\
               export type Node = Elem | Text\n\
               impl Owned for Node {\n  fn release(consume self) {\n    match consume self {\n      \
               Elem(tag, kids) => {\n        drop tag\n        drop kids\n      }\n      \
               Text(s) => {\n        drop s\n      }\n    }\n  }\n}\n\
               type One = { node: Node, k: Int64 }\n\
               fn sum(xs: consume Array<Int64>) -> Int64 {\n  let mut t = 0\n  \
               for x in xs {\n    t = t + x\n  }\n  return t\n}\n\
               fn f(n: consume Node) -> One {\n  return match n {\n    \
               Elem(tag, kids) => One { node: Text(\"x\"), k: sum(kids) },\n    \
               Text(s) => One { node: n, k: 0 },\n  }\n}\n\
               fn main() -> Int64 {\n  let a = f(Elem(\"a\", [1, 2, 3]))\n  \
               let b = f(Text(\"b\"))\n  print(a.k + b.k)\n  return 0\n}\nimport { print } from \"std/io\"\n";
    let want = "handing `kids` on takes apart a `Node`, and another module declares the \
                release of `Node`";
    let dir = common::scratch("sealed-payload");
    let mut bad: Vec<String> = Vec::new();
    std::fs::write(dir.join("m.vyrn"), src).expect("write the program");
    let out = vyrn()
        .current_dir(&dir)
        .env("VYRN_LEAK_CHECK", "1")
        .args(["run", "m.vyrn"])
        .output()
        .expect("vyrn run");
    if out.status.code() != Some(0) || String::from_utf8_lossy(&out.stdout).trim() != "6" {
        bad.push(format!(
            "`run m.vyrn` exited {:?} and said {}{}",
            out.status.code(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let (decl, user) = src.split_at(src.find("type One").expect("the user half"));
    std::fs::write(dir.join("node.vyrn"), decl).expect("write the module");
    let user = format!("import {{ Node, Elem, Text }} from \"./node\"\n{user}");
    std::fs::write(dir.join("away.vyrn"), user).expect("write the program");
    let (ok, text) = refusal_in(dir.to_path_buf(), "away.vyrn", false);
    if ok || !text.lines().next().is_some_and(|l| l.ends_with(want)) {
        bad.push(format!("`check away.vyrn` said {text}"));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n  "));
}

/// A cold cache compiles the generator, and that compile's kernel refusals must
/// reach the host's list once, with their file.
#[test]
fn a_gen_body_is_refused_once_at_its_own_line_cold_and_warm() {
    let dir = common::scratch("gen-body-refusal");
    std::fs::write(
        dir.join("lib.vyrn"),
        "fn sink(t: consume String) -> Int64 { drop t return 0 }\n\
         \n\
         export gen fn gen1(d: String) -> Code {\n\
         \x20   if d == \"never\" {\n\
         \x20       let x = \"a\" + \"b\"\n\
         \x20       let n = sink(x)\n\
         \x20       region { let x = 9 }\n\
         \x20       return vyrn\"\\{x}\"\n\
         \x20   }\n\
         \x20   return vyrn\"export fn v() -> Int64 { return 7 }\"\n\
         }\n",
    )
    .expect("write lib.vyrn");
    std::fs::write(
        dir.join("host.vyrn"),
        "import { gen1 } from \"./lib\"\n\
         import { v } from gen1(\"x\")\n\
         \n\
         fn main() -> Int64 { return v() }\n",
    )
    .expect("write host.vyrn");
    let cold = refused_cold_and_warm(&dir, &["check", "host.vyrn"]);
    assert_eq!(cold.matches("is used here but").count(), 1, "{cold}");
    assert!(cold.starts_with("lib.vyrn:8:"), "{cold}");
}

/// A failed generator's error is the typed refusal its compile states, also
/// when a warm cache skips that compile.
#[test]
fn a_failed_generator_says_its_typed_refusal_cold_and_warm() {
    let dir = common::scratch("gen-typed-trap");
    std::fs::write(
        dir.join("lib.vyrn"),
        "export gen fn g() -> Code {\n\
         \x20   let n = 1\n\
         \x20   n = 2\n\
         \x20   panic(\"stop\")\n\
         \x20   return vyrn\"export fn f() -> Int64 { return 1 }\"\n\
         }\nimport { panic } from \"std/assert\"\n",
    )
    .expect("write lib.vyrn");
    std::fs::write(
        dir.join("host.vyrn"),
        "import { g } from \"./lib\"\n\
         import { f } from g()\n\
         \n\
         fn main() -> Int64 { return f() }\n",
    )
    .expect("write host.vyrn");
    let cold = refused_cold_and_warm(&dir, &["check", "host.vyrn"]);
    assert!(cold.contains("cannot assign to `n`"), "{cold}");
}

/// A generator program's must-use refusal names the generator's module and
/// line, not the importer's.
#[test]
fn a_generator_programs_must_use_refusal_names_its_module() {
    let dir = common::scratch("gen-must-use");
    std::fs::write(
        dir.join("lib.vyrn"),
        "import { fromArray } from \"std/stream\"\nexport gen fn g() -> Code {\n\
         \x20   let xs: Array<Int64> = [1, 2]\n\
         \x20   let s = fromArray(xs)\n\
         \x20   return vyrn\"export fn f() -> Int64 { return 1 }\"\n\
         }\n",
    )
    .expect("write lib.vyrn");
    std::fs::write(
        dir.join("host.vyrn"),
        "import { g } from \"./lib\"\n\
         import { f } from g()\n\
         \n\
         fn main() -> Int64 { return f() }\n",
    )
    .expect("write host.vyrn");
    let cold = refused_cold_and_warm(&dir, &["check", "host.vyrn"]);
    assert!(cold.starts_with("lib.vyrn:4:"), "{cold}");
}

/// A generator program the typed judgment refuses is refused even when its
/// run succeeds. `emit-gen` checks no host, so only the engine can say it.
#[test]
fn a_refused_generator_program_is_refused_when_its_run_succeeds() {
    let dir = common::scratch("gen-typed-ran");
    std::fs::write(
        dir.join("lib.vyrn"),
        "export gen fn g() -> Code {\n\
         \x20   let n = 1\n\
         \x20   n = 2\n\
         \x20   return vyrn\"export fn f() -> Int64 { return 1 }\"\n\
         }\n",
    )
    .expect("write lib.vyrn");
    std::fs::write(
        dir.join("host.vyrn"),
        "import { g } from \"./lib\"\n\
         import { f } from g()\n\
         \n\
         fn main() -> Int64 { return f() }\n",
    )
    .expect("write host.vyrn");
    let cold = refused_cold_and_warm(&dir, &["emit-gen", "host.vyrn"]);
    assert!(cold.starts_with("lib.vyrn:3:5: cannot assign"), "{cold}");
}

/// A `_` binder over a must-use value is refused with a fix the user can
/// write, at a `for .. in consume` and at a `match consume` arm alike.
#[test]
fn a_wildcard_over_a_must_use_value_names_a_fix_that_binds_a_name() {
    let dir = common::scratch("wild-must-use");
    let head = "type Tok = { n: Int64 }\n\nimpl MustUse for Tok {}\n\nfn main() -> Int64 {\n";
    let loops = "    let xs: Array<Tok> = [Tok { n: 1 }]\n    for _ in consume xs {\n    }\n";
    let arms = "    let o: Option<Tok> = Some(Tok { n: 1 })\n    match consume o {\n\
                \x20       Some(_) => print(\"s\"),\n        None => print(\"n\"),\n    }\n";
    for (file, body, line) in [("f.vyrn", loops, 7), ("m.vyrn", arms, 8)] {
        let src = format!("{head}{body}    return 0\n}}\n");
        std::fs::write(dir.join(file), common::with_imports(&src)).expect("write");
        let out = vyrn()
            .current_dir(&dir)
            .args(["check", file])
            .output()
            .expect("run vyrn");
        let err = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
        let says = format!(
            "{file}:{line}:0: `_` is a `Tok` and is never disposed\n  note: a `_` binder gives \
             the `Tok` no name to hand on: bind a name, such as `t`, and pass `t` to a \
             `consume` parameter, return it, or release it with `drop t`\n"
        );
        assert_eq!((out.status.code(), err), (Some(1), says));
    }
}

/// `proved` judges the project's program, a generator's module included, and
/// not the generator's own program, whose `main` reads `args()`. So a check
/// made warm after `proved` joins the manifest refuses what a cold one does.
#[test]
fn a_proved_generator_module_is_refused_alike_warm_and_cold() {
    let dir = common::scratch("gen-proved");
    std::fs::write(
        dir.join("lib.vyrn"),
        "fn pick(xs: Array<Int64>, i: Int64) -> Int64 {\n\
         \x20   return xs[i]\n\
         }\n\
         \n\
         export gen fn g() -> Code {\n\
         \x20   let n = pick([1], 0)\n\
         \x20   return vyrn\"export fn f() -> Int64 { return 1 }\"\n\
         }\n",
    )
    .expect("write lib.vyrn");
    std::fs::write(
        dir.join("host.vyrn"),
        "import { g } from \"./lib\"\n\
         import { f } from g()\n\
         \n\
         fn main() -> Int64 { return f() }\n",
    )
    .expect("write host.vyrn");
    let check = |cached: bool| {
        let mut c = vyrn();
        c.current_dir(&dir)
            .env("VYRN_GEN_CACHE_DIR", dir.join("cache"));
        match cached {
            true => c.env_remove("VYRN_NO_GEN_CACHE"),
            false => c.env("VYRN_NO_GEN_CACHE", "1"),
        };
        let out = c.args(["check", "host.vyrn"]).output().expect("run vyrn");
        let err = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
        (out.status.code(), err)
    };
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project { main: "host.vyrn" }
"#,
    )
    .expect("write vyrn.von");
    assert_eq!(check(true).0, Some(0), "{}", check(true).1);
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project { main: "host.vyrn", proved: ["**"] }
"#,
    )
    .expect("write vyrn.von");
    let cold = check(false);
    assert_eq!(
        check(true),
        cold,
        "the answer depends on the generator cache"
    );
    assert_eq!(cold.0, Some(1));
    assert!(
        cold.1.starts_with("lib.vyrn:2:0: the index check stays"),
        "{}",
        cold.1
    );
    assert_eq!(
        cold.1.lines().filter(|l| l.contains("index check")).count(),
        1,
        "{}",
        cold.1
    );
}

/// Runs `vyrn` with `args` in `dir` twice over one generator cache, cold then
/// warm, and returns the refusal's stderr, which must not depend on the cache.
fn refused_cold_and_warm(dir: &Path, args: &[&str]) -> String {
    let check = || {
        let out = vyrn()
            .current_dir(dir)
            .env("VYRN_GEN_CACHE_DIR", dir.join("cache"))
            .env_remove("VYRN_NO_GEN_CACHE")
            .args(args)
            .output()
            .expect("run vyrn");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n"),
        )
    };
    let (cold_ok, cold) = check();
    let (warm_ok, warm) = check();
    assert!(!cold_ok && !warm_ok, "accepted:\n{cold}\n{warm}");
    assert_eq!(cold, warm, "the answer depends on the generator cache");
    cold
}

/// The primitive that turns a reflected type into `Code` exists only in a
/// generator host, which the engine builds after the check, so no generator
/// can turn text into `Code` through it.
#[test]
fn a_generator_cannot_call_the_reflected_type_primitive() {
    let dir = common::scratch("gen-code-primitive");
    std::fs::write(
        dir.join("lib.vyrn"),
        "export gen fn mk(n: Int64) -> Code {\n\
         \x20   return __vyrnGenCode(\"export fn v() -> Int64 { return 7 }\")\n\
         }\n",
    )
    .expect("write lib.vyrn");
    std::fs::write(
        dir.join("host.vyrn"),
        "import { mk } from \"./lib\"\n\
         import { v } from mk(1)\n\
         \n\
         fn main() -> Int64 { return v() }\n",
    )
    .expect("write host.vyrn");
    let cold = refused_cold_and_warm(&dir, &["check", "host.vyrn"]);
    assert!(
        cold.contains("call to unknown function `__vyrnGenCode`"),
        "{cold}"
    );
}

/// A module a generator writes is `Code`, whose spans name its authors, so an
/// imported generator that returns a `String` is refused before it runs.
#[test]
fn an_imported_generator_returns_code() {
    let dir = common::scratch("gen-returns-string");
    std::fs::write(
        dir.join("lib.vyrn"),
        "export gen fn mk(n: Int64) -> String {
             return \"export fn v() -> Int64 { return 7 }\"
         }
",
    )
    .expect("write lib.vyrn");
    std::fs::write(
        dir.join("host.vyrn"),
        "import { mk } from \"./lib\"
         import { v } from mk(1)
         
         fn main() -> Int64 { return v() }
",
    )
    .expect("write host.vyrn");
    let cold = refused_cold_and_warm(&dir, &["check", "host.vyrn"]);
    assert!(
        cold.contains(
            "host.vyrn:2:0: generator `mk` returns `String`; an imported generator returns `Code`"
        ),
        "{cold}"
    );
}

/// `moduleCode`'s entry exists only in a generator host, which the engine
/// builds after the check, so no generator calls it past `moduleCode`'s gate.
#[test]
fn a_generator_cannot_call_the_module_code_entry() {
    let dir = common::scratch("gen-module-code-entry");
    std::fs::write(
        dir.join("lib.vyrn"),
        "export gen fn mk(p: String) -> Code {\n\
         \x20   let m = __vyrnGenModuleCode(p)\n\
         \x20   return m.types[0].decl\n\
         }\n",
    )
    .expect("write lib.vyrn");
    std::fs::write(dir.join("c.vyrn"), "export type T = { n: Int64 }\n").expect("write c.vyrn");
    std::fs::write(
        dir.join("host.vyrn"),
        "import { mk } from \"./lib\"\n\
         import { T } from mk(\"./c\")\n\
         \n\
         fn main() -> Int64 { return 0 }\n",
    )
    .expect("write host.vyrn");
    let cold = refused_cold_and_warm(&dir, &["check", "host.vyrn"]);
    assert!(
        cold.contains("call to unknown function `__vyrnGenModuleCode`"),
        "{cold}"
    );
}

/// A prelude record that holds `Code` is generation-only as `Code` is, so a
/// user record cannot carry one out of generation.
#[test]
fn a_user_record_cannot_hold_a_param_code() {
    let dir = common::scratch("param-code-record");
    std::fs::write(
        dir.join("host.vyrn"),
        "type Kept = { p: ParamCode }\n\nfn main() -> Int64 { return 0 }\n",
    )
    .expect("write host.vyrn");
    let out = vyrn()
        .current_dir(&*dir)
        .args(["check", "host.vyrn"])
        .output()
        .expect("vyrn check");
    let err = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
    assert!(!out.status.success(), "accepted:\n{err}");
    assert!(
        err.starts_with("host.vyrn:1:0: the `ParamCode` type is only available during generation"),
        "{err}"
    );
}

/// A gen fn no program runs as a generator is judged by the program that
/// holds it, which is the only build that sees it.
#[test]
fn a_gen_body_no_program_runs_is_refused() {
    let dir = common::scratch("gen-body-unran");
    std::fs::write(
        dir.join("lib.vyrn"),
        "fn sink(t: consume String) -> Int64 { drop t return 0 }\n\
         \n\
         export fn plain() -> Int64 { return 3 }\n\
         \n\
         export gen fn unran(d: String) -> Code {\n\
         \x20   let x = \"a\" + \"b\"\n\
         \x20   let n = sink(x)\n\
         \x20   region { let x = 9 }\n\
         \x20   return vyrn\"\\{x}\"\n\
         }\n",
    )
    .expect("write lib.vyrn");
    std::fs::write(
        dir.join("host.vyrn"),
        "import { plain } from \"./lib\"\n\nfn main() -> Int64 { return plain() }\n",
    )
    .expect("write host.vyrn");
    let out = vyrn()
        .current_dir(&*dir)
        .args(["check", "host.vyrn"])
        .output()
        .expect("vyrn check");
    let err = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
    assert!(!out.status.success(), "accepted:\n{err}");
    assert!(err.starts_with("lib.vyrn:9:"), "{err}");
}

/// A module whose `secret` and `mk` only `./friend` may import.
const QUALIFIED_LIB: &str = "export to \"./friend\" fn secret() -> Int64 { return 7 }\n\
     export fn open() -> Int64 { return 1 }\n\
     export to \"./friend\" gen fn mk(x: String) -> Code { return vyrn\"export fn made() -> Int64 { return 3 }\" }\n";

/// What `vyrn check` says of `src`, saved as `file` beside [`QUALIFIED_LIB`]
/// saved as `lib.vyrn`: success, and standard error.
fn check_beside_qualified(tag: &str, file: &str, src: &str) -> (bool, String) {
    let dir = common::scratch(tag);
    std::fs::write(dir.join("lib.vyrn"), QUALIFIED_LIB).expect("write lib.vyrn");
    std::fs::write(dir.join(file), src).expect("write the importer");
    let out = vyrn()
        .current_dir(&*dir)
        .args(["check", file])
        .output()
        .expect("vyrn check");
    let err = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
    (out.status.success(), err)
}

#[test]
fn an_import_of_an_export_to_declaration_from_a_module_it_names_is_accepted() {
    let src = "import { secret } from \"./lib\"\nfn main() -> Int64 { return secret() }\n";
    let (ok, err) = check_beside_qualified("export-to-friend", "friend.vyrn", src);
    assert!(ok, "{err}");
}

#[test]
fn an_import_of_an_export_to_declaration_from_another_module_is_refused() {
    let src = "import { secret } from \"./lib\"\nfn main() -> Int64 { return secret() }\n";
    let (ok, err) = check_beside_qualified("export-to-import", "other.vyrn", src);
    assert!(!ok, "accepted");
    assert_eq!(
        err,
        "other.vyrn:1:0: `secret` is exported from `./lib` only to `./friend`\n"
    );
}

#[test]
fn a_namespace_use_of_an_export_to_declaration_is_refused_where_it_is_used() {
    let src = "import * as l from \"./lib\"\nfn main() -> Int64 { return l.open() + l.secret() }\n";
    let (ok, err) = check_beside_qualified("export-to-ns", "other.vyrn", src);
    assert!(!ok, "accepted");
    assert_eq!(
        err,
        "other.vyrn:2:0: `secret` is exported from `./lib` only to `./friend`\n"
    );
}

#[test]
fn a_generator_import_of_an_export_to_gen_fn_is_refused() {
    let src = "import { open } from \"./lib\"\nimport { made } from mk(\"x\")\n\
               fn main() -> Int64 { return made() + open() }\n";
    let (ok, err) = check_beside_qualified("export-to-gen", "other.vyrn", src);
    assert!(!ok, "accepted");
    assert_eq!(
        err,
        "other.vyrn:2:0: `mk` is exported from `./lib` only to `./friend`\n"
    );
}

/// What `vyrn check main.vyrn` says in a directory of `files`: success, and
/// standard error.
fn check_modules(tag: &str, files: &[(&str, &str)]) -> (bool, String) {
    let dir = common::scratch(tag);
    for (name, src) in files {
        std::fs::write(dir.join(name), src).expect("write a module");
    }
    let out = vyrn()
        .current_dir(&*dir)
        .args(["check", "main.vyrn"])
        .output()
        .expect("vyrn check");
    let err = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
    (out.status.success(), err)
}

/// Each run hashes apart, so three runs catch a walk in hash order.
#[test]
fn unimported_bounds_are_refused_in_the_order_they_are_written() {
    let lib = "export protocol Alpha { fn a(self) -> Int64 }\n\
               export protocol Beta { fn b(self) -> Int64 }\n\
               export protocol Gamma { fn c(self) -> Int64 }\n\
               export protocol Delta { fn d(self) -> Int64 }\n";
    let main = "import { Alpha } from \"./lib\"\n\
                fn f<A: Beta, B: Gamma, C: Delta, D: Alpha>(a: A, b: B, c: C, d: D) -> Int64 { return 0 }\n\
                fn main() -> Int64 { return 0 }\n";
    let said = |p: &str| {
        format!(
            "main.vyrn:2:0: protocol `{p}` is defined in `./lib` but not imported here: \
             add it to an `import {{ .. }} from` list\n"
        )
    };
    let want = [said("Beta"), said("Gamma"), said("Delta")].concat();
    for _ in 0..3 {
        let files = [("lib.vyrn", lib), ("main.vyrn", main)];
        assert_eq!(check_modules("bound-order", &files), (false, want.clone()));
    }
}

/// A type's own functions live in its module even where another module
/// declares a type of the same name.
#[test]
fn an_impl_beside_its_type_is_accepted_when_another_module_shares_the_name() {
    let lib = "export type Cfg = { n: Int64 }\n\
               impl Cfg {\n    fn make() -> Cfg {\n        return Cfg { n: 2 }\n    }\n}\n\
               export fn open() -> Int64 { return Cfg.make().n }\n";
    let main = "import { open } from \"./lib\"\n\
                type Cfg = { m: Int64 }\n\
                fn main() -> Int64 { return open() + Cfg { m: 1 }.m }\n";
    for _ in 0..3 {
        let files = [("lib.vyrn", lib), ("main.vyrn", main)];
        assert_eq!(check_modules("type-home", &files), (true, String::new()));
    }
}

/// What `vyrn check` says of `src`, saved as `file` beside a `lib.vyrn` whose
/// `helper` is `export to` the path `to`, and a `g.vyrn` whose `make` writes a
/// module that imports `helper`: success, and standard error.
fn check_beside_generator(tag: &str, to: &str, file: &str, src: &str) -> (bool, String) {
    let dir = common::scratch(tag);
    let lib = format!("export to \"{to}\" fn helper() -> Int64 {{ return 7 }}\n");
    let g = "export gen fn make(x: String) -> Code {\n    return vyrn\"import { helper } from \\\"./lib\\\"\\nexport fn made() -> Int64 { return helper() }\\n\"\n}\n";
    std::fs::write(dir.join("lib.vyrn"), lib).expect("write lib.vyrn");
    std::fs::write(dir.join("g.vyrn"), g).expect("write g.vyrn");
    std::fs::write(dir.join(file), src).expect("write the importer");
    let out = vyrn()
        .current_dir(&*dir)
        .args(["check", file])
        .output()
        .expect("vyrn check");
    let err = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
    (out.status.success(), err)
}

/// An importer of `make` from `g.vyrn`.
const GENERATED_IMPORTER: &str = "import { make } from \"./g\"\nimport { made } from make(\"a\")\n\
     fn main() -> Int64 { return made() }\n";

#[test]
fn a_generated_import_of_an_export_to_its_generators_module_is_accepted() {
    let (ok, err) =
        check_beside_generator("export-to-gen-ok", "./g", "main.vyrn", GENERATED_IMPORTER);
    assert!(ok, "{err}");
}

#[test]
fn a_generated_import_of_an_export_to_its_importer_is_refused() {
    let (ok, err) = check_beside_generator(
        "export-to-gen-importer",
        "./main",
        "main.vyrn",
        GENERATED_IMPORTER,
    );
    assert!(!ok, "accepted");
    assert!(
        err.starts_with("g.vyrn:2:0: `helper` is exported from `./lib` only to `./main`\n"),
        "{err}"
    );
    assert!(
        err.contains("note: in generated code generated by make(\"a\")"),
        "{err}"
    );
}

#[test]
fn a_hand_written_import_of_an_export_to_a_generators_module_is_refused() {
    let src = "import { helper } from \"./lib\"\nfn main() -> Int64 { return helper() }\n";
    let (ok, err) = check_beside_generator("export-to-gen-hand", "./g", "hand.vyrn", src);
    assert!(!ok, "accepted");
    assert_eq!(
        err,
        "hand.vyrn:1:0: `helper` is exported from `./lib` only to `./g`\n"
    );
}

/// `std/vyx` shares its page reflection with `std/web/pages` and its editor companion
/// only.
#[test]
fn a_user_import_of_a_std_vyx_helper_for_std_ui_is_refused() {
    let dir = common::scratch("export-to-std");
    let src = "import { vyxPageShape } from \"std/vyx\"\nfn main() -> Int64 { return 0 }\n";
    std::fs::write(dir.join("app.vyrn"), src).expect("write app.vyrn");
    let out = vyrn()
        .current_dir(&*dir)
        .args(["check", "app.vyrn"])
        .output()
        .expect("vyrn check");
    let err = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
    assert!(!out.status.success(), "accepted");
    assert_eq!(
        err,
        "app.vyrn:1:0: `vyxPageShape` is exported from `std/vyx` only to `std/web/pages`, `std/web/pages.editor`\n"
    );
}

/// A page mounts through `pages`, whose router imports `vyxPage` as `std/web/pages`.
#[test]
fn a_user_import_of_a_vyx_page_generator_is_refused() {
    let dir = common::scratch("export-to-vyxpage");
    let src = "import { vyxPage } from \"std/vyx\"\nfn main() -> Int64 { return 0 }\n";
    std::fs::write(dir.join("app.vyrn"), src).expect("write app.vyrn");
    let out = vyrn()
        .current_dir(&*dir)
        .args(["check", "app.vyrn"])
        .output()
        .expect("vyrn check");
    let err = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
    assert!(!out.status.success(), "accepted");
    assert_eq!(
        err,
        "app.vyrn:1:0: `vyxPage` is exported from `std/vyx` only to `std/web/pages`\n"
    );
}

#[test]
fn an_export_to_path_that_does_not_resolve_is_refused_at_its_declaration() {
    let src =
        "export to \"nowhere\" fn f() -> Int64 { return 1 }\nfn main() -> Int64 { return f() }\n";
    let (ok, err) = check_beside_qualified("export-to-unresolved", "other.vyrn", src);
    assert!(!ok, "accepted");
    assert!(
        err.starts_with("other.vyrn:1:0: cannot resolve import `nowhere`"),
        "{err}"
    );
}

#[test]
fn an_extern_fn_takes_no_export_to() {
    let src = "export to \"./lib\" extern fn f() -> Int64 { return 1 }\nfn main() -> Int64 { return 0 }\n";
    let (ok, err) = check_beside_qualified("export-to-extern", "other.vyrn", src);
    assert!(!ok, "accepted");
    assert_eq!(
        err,
        "other.vyrn:1:19: an `extern fn` takes no `export to`: the JS host imports it, not a module\n"
    );
}

/// Declarations whose `Ow` release stores into `gs`, the module state a
/// `for x in gs` loop walks.
const RELEASE_WRITES_GS: &str = "let mut gs: Array<Int64> = [1, 2, 3, 4]
type Ow = { d: Array<Int64>, tag: Int64 }
impl Owned for Ow {
    fn release(consume self) {
        gs = [70, 71, 72, 73]
        let d = consume self.d
        drop d
    }
}
";

/// Asserts that `check` refuses [`RELEASE_WRITES_GS`] followed by `rest`
/// first on `line`, for the write of `gs`.
fn release_refused(scratch: &str, rest: &str, line: usize) {
    let dir = common::scratch(scratch);
    let src = RELEASE_WRITES_GS.to_string() + rest;
    std::fs::write(dir.join("release.vyrn"), src).expect("write the program");
    let (ok, text) = refusal_in(dir.to_path_buf(), "release.vyrn", false);
    let want =
        format!("release.vyrn:{line}:0: `gs` is written here while `gs` still reads out of it");
    assert!(
        !ok && text.lines().next().is_some_and(|l| l.ends_with(&want)),
        "`check` said {text}"
    );
}

/// The release the scope exit runs writes `gs` where the scope ends, at its
/// last statement's line.
#[test]
fn a_scope_exit_whose_release_writes_the_iterated_global_is_refused() {
    let rest = "fn main() -> Int64 {
    for x in gs {
        let o = Ow { d: [x], tag: x }
        print(o.tag.toString())
    }
    return 0
}
import { print } from \"std/io\"\n";
    release_refused("release-exit", rest, 13);
}

/// A store releases the value it displaces.
#[test]
fn a_store_whose_release_writes_the_iterated_global_is_refused() {
    let rest = "fn main() -> Int64 {
    let mut o = Ow { d: [0], tag: 0 }
    for x in gs {
        o = Ow { d: [x], tag: x }
    }
    return o.tag
}
";
    release_refused("release-store", rest, 13);
}

/// A record with no release of its own runs its fields' releases.
#[test]
fn a_nested_release_that_writes_the_iterated_global_is_refused() {
    let rest = "type Box = { inner: Ow, n: Int64 }
fn main() -> Int64 {
    for x in gs {
        let b = Box { inner: Ow { d: [x], tag: x }, n: x }
        print(b.n.toString())
    }
    return 0
}
import { print } from \"std/io\"\n";
    release_refused("release-nested", rest, 14);
}

/// A callee that releases an `Ow` at its own scope exit writes `gs` at the
/// call.
#[test]
fn a_call_whose_callee_releases_into_the_iterated_global_is_refused() {
    let rest = "fn make(x: Int64) -> Int64 {
    let o = Ow { d: [x], tag: x }
    return o.tag
}
fn main() -> Int64 {
    for x in gs {
        print(make(x).toString())
    }
    return 0
}
import { print } from \"std/io\"\n";
    release_refused("release-callee", rest, 16);
}

/// A generic declared `release` has no instance until its row is placed, so
/// the effect judgment reads it as written.
#[test]
fn a_generic_release_that_writes_the_iterated_global_is_refused() {
    let rest = "type Gw<T> = { d: Array<T> }
impl<T> Owned for Gw<T> {
    fn release(consume self) {
        gs = [70, 71, 72, 73]
        let d = consume self.d
        drop d
    }
}
fn main() -> Int64 {
    for x in gs {
        let g = Gw { d: [x] }
        print(x.toString())
    }
    return 0
}
import { print } from \"std/io\"\n";
    release_refused("release-generic", rest, 21);
}

// A take of a join that borrows draws one sentence, worded by the place the
// reader wrote and not by the slot that keeps the made value.
#[test]
fn a_refused_join_draws_one_sentence_and_names_no_temporary() {
    for f in [
        "r37_join_of_a_borrow_then_an_owned_if_arm.vyrn",
        "r38_join_of_an_owned_then_a_borrowed_if_arm.vyrn",
        "r39_join_of_a_borrowed_then_an_owned_match_arm.vyrn",
        "r40_join_of_an_owned_then_a_borrowed_match_arm.vyrn",
    ] {
        let (ok, text) = refusal(f, false);
        assert!(!ok, "{f}: the checker accepted it");
        assert_eq!(
            text.matches(f).count(),
            1,
            "{f}: more than one sentence:\n{text}"
        );
        assert!(!text.contains('@'), "{f}: names a temporary:\n{text}");
    }
}

/// A std module whose own load refuses one of its bodies names that module's
/// file, not the importer's, as `std/<name>.vyrn` wherever the std copy lies.
#[test]
fn a_std_modules_own_refusal_names_its_file() {
    let dir = common::scratch("std-own-refusal");
    let std_dir = std_copy(&dir);
    let strings = std_dir.join("strings.vyrn");
    let text = std::fs::read_to_string(&strings).expect("read strings.vyrn");
    let head = "    fn repeat(self, n: Int64) -> String {\n";
    let at = text.find(head).expect("strings.vyrn declares repeat") + head.len();
    let line = text[..at].lines().count() + 1;
    let bad = format!(
        "{}        let bad: Int64 = \"x\"\n{}",
        &text[..at],
        &text[at..]
    );
    std::fs::write(&strings, bad).expect("write strings.vyrn");
    let main = "fn main() -> Int64 {\n    \
                print(\"a\".repeat(2))\n    return 0\n}\nimport { print } from \"std/io\"\n";
    std::fs::write(dir.join("main.vyrn"), main).expect("write main.vyrn");
    let out = vyrn()
        .current_dir(&*dir)
        .args(["check", "main.vyrn"])
        .env("VYRN_STD", &std_dir)
        .output()
        .expect("vyrn check");
    let err = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
    let says = format!("strings.vyrn:{line}:13: `bad` declared Int64 but initializer is String\n");
    assert!(!out.status.success(), "accepted");
    assert_eq!(err, format!("std/{says}"));
}

/// A std impl member's body is read only where a root reaches it, as a std
/// function's is: its refusal stops the roots that call it and no other.
#[test]
fn a_std_impl_members_refusal_stops_only_its_callers() {
    let std = EditedStd::new(
        "std-member-reach",
        "web/routes",
        "out.validator = true",
        "out.validator = 5",
    );
    let import = "import { Route } from \"std/web/routes\"\n\n";
    let call = "fn tagged(r: consume Route) -> Route {\n    return r.etag()\n}\n\n";
    let main = "fn main() -> Int64 {\n    return 0\n}\n";
    let quiet = format!("{import}{main}");
    let calls = format!("{import}{call}{main}");
    std::fs::write(std.0.join("quiet.vyrn"), quiet).expect("write quiet.vyrn");
    std::fs::write(std.0.join("calls.vyrn"), calls).expect("write calls.vyrn");
    let (ok, err) = std.run(&["check", "quiet.vyrn"]);
    assert!(ok, "refused:\n{err}");
    let (ok, err) = std.run(&["check", "calls.vyrn"]);
    assert!(!ok, "accepted");
    let http = std::fs::read_to_string(std.1.join("web/routes.vyrn")).expect("read http.vyrn");
    let line = 1 + (http.lines().position(|l| l.contains("out.validator = 5"))).expect("etag");
    assert_eq!(
        err,
        format!("std/web/routes.vyrn:{line}:25: field `validator` is Bool but assigned Int64\n")
    );
}

/// A std impl block of a protocol no root reaches is read only where one
/// does: its conformance refusal stops the roots that call its member.
#[test]
fn a_std_impl_blocks_refusal_stops_only_its_protocols_callers() {
    let std = EditedStd::new(
        "std-block-reach",
        "option",
        "fn map<A, B>(consume self: Option<A>, f: fn(A) -> B) -> Option<B> {",
        "fn map<A, B>(consume self: Option<A>, f: fn(A) -> B) -> Option<Int64> {",
    );
    let main = "fn main() -> Int64 {\n    let xs = [1, 2]\n    return xs.length\n}\n";
    let calls = "fn main() -> Int64 {\n    return Some(1).map(x -> x + 1) ?? 0\n}\n";
    std::fs::write(std.0.join("quiet.vyrn"), main).expect("write quiet.vyrn");
    std::fs::write(std.0.join("calls.vyrn"), calls).expect("write calls.vyrn");
    let (ok, err) = std.run(&["check", "quiet.vyrn"]);
    assert!(ok, "refused:\n{err}");
    let (ok, err) = std.run(&["check", "calls.vyrn"]);
    assert!(!ok, "accepted");
    assert_eq!(
        err,
        "std/option.vyrn:35:8: `impl Mappable for Option<_>` does not match protocol `Mappable`: \
         it declares `fn map(consume self: Option<A>, fn(A) -> B) -> Option<B>`, \
         this provides `fn map(consume self: Option<A>, fn(A) -> B) -> Option<Int64>`\n\
         std/option.vyrn:37:24: `Some` payload is B but Option<Int64> was expected\n"
    );
}

#[test]
fn a_std_rows_constructor_parameter_scopes_its_body() {
    let dir = common::scratch("std-ctor-row");
    let std_dir = std_copy(&dir);
    let module = "export protocol Pointed {\n    fn wrap<A>(x: consume A) -> Self<A>\n}\n\n\
        impl Pointed for Option<_> {\n    fn wrap<A>(x: consume A) -> Option<A> {\n        return Some(x)\n    }\n}\n\n\
        export fn twice<F<_>: Pointed>(x: Int64) -> F<Int64> {\n    return F.wrap(x * 2)\n}\n";
    std::fs::write(std_dir.join("pointed.vyrn"), module).expect("write std/pointed.vyrn");
    let root = "import { twice } from \"std/pointed\"\n\n\
        fn main() -> Int64 {\n    let o: Option<Int64> = twice(21)\n    return o ?? 0\n}\n";
    std::fs::write(dir.join("root.vyrn"), root).expect("write root.vyrn");
    let (ok, err) = EditedStd(dir, std_dir).run(&["check", "root.vyrn"]);
    assert!(ok, "refused:\n{err}");
}

/// Builds each root beside a std module `sized` of source `module`: its name,
/// its function over an import of `names`, and whether it is accepted. A
/// refused one reports `wrong`, which only the body it reaches states. A check
/// reports the module's every body once a root reaches one, so it witnesses
/// nothing here.
fn builds_beside_sized(
    scratch: &str,
    module: &str,
    names: &str,
    roots: &[(&str, &str, bool)],
    wrong: &str,
) {
    let dir = common::scratch(scratch);
    let std_dir = std_copy(&dir);
    std::fs::write(std_dir.join("sized.vyrn"), module).expect("write std/sized.vyrn");
    let std = EditedStd(dir, std_dir);
    let import = format!("import {{ {names} }} from \"std/sized\"\n\n");
    let main = "\n\nfn main() -> Int64 {\n    return 0\n}\n";
    for (name, call, accepted) in roots {
        let file = format!("{name}.vyrn");
        std::fs::write(std.0.join(&file), format!("{import}{call}{main}")).expect("write a root");
        let wasm = format!("{name}.wasm");
        let (ok, err) = std.run(&["build", &file, "-o", &wasm]);
        match accepted {
            true => assert!(ok, "{name} refused:\n{err}"),
            false => assert_eq!(err, wrong, "{name}"),
        }
    }
}

/// A build reaches an impl member by the receiver's type where the syntax
/// names it, and by the member's name where it does not.
#[test]
fn a_typed_receiver_reaches_only_its_impls_member() {
    let module = "export protocol Sized {\n    fn heft(read self) -> Int64\n}\n\n\
        export type Box = { export n: Int64 }\n\nexport type Bag = { export n: Int64 }\n\n\
        impl Sized for Box {\n    fn heft(read self) -> Int64 {\n        return self.n\n    }\n}\n\n\
        impl Sized for Bag {\n    fn heft(read self) -> Int64 {\n        let wrong: Bool = 5\n        return self.n\n    }\n}\n";
    let roots = [
        (
            "param",
            "fn of(b: Box) -> Int64 {\n    return b.heft()\n}",
            true,
        ),
        (
            "lit",
            "fn of() -> Int64 {\n    let b = Box { n: 3 }\n    return b.heft()\n}",
            true,
        ),
        (
            "bag",
            "fn of() -> Int64 {\n    let b: Bag = Bag { n: 3 }\n    return b.heft()\n}",
            false,
        ),
        (
            "index",
            "fn of(xs: Array<Box>) -> Int64 {\n    return xs[0].heft()\n}",
            false,
        ),
    ];
    let wrong = "std/sized.vyrn:17:13: `wrong` declared Bool but initializer is Int64\n";
    builds_beside_sized("std-keyed-reach", module, "Box, Bag, Sized", &roots, wrong);
}

/// A union's impl member is reached by the union and by each of its cases, and
/// by no other type.
#[test]
fn a_unions_impl_member_is_reached_by_it_and_its_cases() {
    let module = "export protocol Sized {\n    fn heft(read self) -> Int64\n}\n\n\
        export type Box = { export n: Int64 }\n\nexport type Dot = {}\n\n\
        export type Ring = { export r: Int64 }\n\nexport type Shape = Dot | Ring\n\n\
        impl Sized for Box {\n    fn heft(read self) -> Int64 {\n        return self.n\n    }\n}\n\n\
        impl Sized for Shape {\n    fn heft(read self) -> Int64 {\n        let wrong: Bool = 5\n        return 1\n    }\n}\n";
    let roots = [
        (
            "other",
            "fn of(b: Box) -> Int64 {\n    return b.heft()\n}",
            true,
        ),
        (
            "whole",
            "fn of(s: Shape) -> Int64 {\n    return s.heft()\n}",
            false,
        ),
        (
            "case",
            "fn of(r: Ring) -> Int64 {\n    return r.heft()\n}",
            false,
        ),
    ];
    let wrong = "std/sized.vyrn:21:13: `wrong` declared Bool but initializer is Int64\n";
    let names = "Box, Dot, Ring, Shape, Sized";
    builds_beside_sized("std-union-reach", module, names, &roots, wrong);
}

/// A std impl of a protocol the language calls unspelled is read whole: a root
/// that reaches its member only through `+` runs.
#[test]
fn a_std_add_impl_reached_by_plus_runs() {
    let lib = "export type Money = { export cents: Int64 }\n\nimpl Add for Money {\n    fn add(self, other: Money) -> Money {\n        return Money { cents: self.cents + other.cents }\n    }\n}\n";
    let root = "import { Money } from \"std/money\"\n\nfn main() -> Int64 {\n    return (Money { cents: 1 } + Money { cents: 2 }).cents\n}\n";
    assert_eq!(
        std_module_run("std-add-reach", "money", lib, root),
        (3, String::new())
    );
}

/// A std `FromString` impl a root reaches only through a literal runs.
#[test]
fn a_std_fromstring_impl_reached_by_a_literal_runs() {
    let lib = "export type Tag = { export text: String }\n\nimpl FromString for Tag {\n    fn fromString(s: String) -> Tag {\n        return Tag { text: s + \"!\" }\n    }\n}\n";
    let root = "import { Tag } from \"std/tag\"\n\nfn main() -> Int64 {\n    let t: Tag = \"hi\"\n    return t.text.byteLength\n}\n";
    assert_eq!(
        std_module_run("std-fromstring-reach", "tag", lib, root),
        (3, String::new())
    );
}

/// A type parameter calls a static member of its bound, and a string literal
/// expected as one calls its `FromString` member: each instance runs its own
/// impl member.
#[test]
fn a_type_parameter_calls_its_bounds_members() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/check/a_type_parameter_calls_its_bounds_members.vyrn");
    let out = vyrn().arg("run").arg(&root).output().expect("vyrn");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!((out.status.code(), err.as_ref()), (Some(14), ""));
}

/// A call of a protocol's member writes the type parameters that its arguments do
/// not fix, an order among them, and each instance runs the impl member under them.
#[test]
fn a_member_writes_its_type_arguments() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/check/a_member_writes_its_type_arguments.vyrn");
    let out = vyrn().arg("run").arg(&root).output().expect("vyrn");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!((out.status.code(), err.as_ref()), (Some(71), ""));
}

/// A static member of a generic impl has no argument to solve the impl's
/// parameters from: the type it is called on does, a constant only the body
/// reads included.
#[test]
fn a_static_member_reads_its_impls_constant() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/check/a_static_member_reads_its_impls_constant.vyrn");
    let out = vyrn().arg("run").arg(&root).output().expect("vyrn");
    let said = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        said,
        "Int8\nInt64\nInt32\n3 of text\n9 of 2 of Int16\n7\n",
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A tag's hole takes what `print` takes: a number `Value` has no case for was
/// refused, with the advice to write an `impl Show` that it has.
#[test]
fn a_template_hole_takes_what_print_takes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/check/a_template_hole_takes_what_print_takes.vyrn");
    let out = vyrn().arg("run").arg(&root).output().expect("vyrn");
    let said = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        said,
        "int 1;text kk;text kkz;bool true;text qq;text xx;\n\
         text own;text Point { x: 1, name: qq };text [xx, y];text LOUD;int 4;\
         text Some { value: 2 };\n\
         int 200;int -5;text 7;text 1.5;text 2.5;\n\
         int 4;int 4;int 3;int 3;text 1.25;text 1.25;text kk;text kk;\
         text Point { x: 1, name: qq };text Point { x: 1, name: qq };\n",
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `Name?(v)` takes a type over any number, not over `Int64` alone.
#[test]
fn a_try_construction_takes_every_scalar_base() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/check/a_try_construction_takes_every_scalar_base.vyrn");
    let out = vyrn().arg("run").arg(&root).output().expect("vyrn");
    let said = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        said,
        "no port 80\nport 8080\nshare 0.25\nno share\nlow -128\nnot low\nhalf 0.75\n",
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `vyrn run root` over a std copy that holds `module` as `lib`: its exit code
/// and standard error.
fn std_module_run(tag: &str, module: &str, lib: &str, root: &str) -> (i32, String) {
    let dir = common::scratch(tag);
    let std_dir = std_copy(&dir);
    std::fs::write(std_dir.join(format!("{module}.vyrn")), lib).expect("write the std module");
    std::fs::write(dir.join("root.vyrn"), root).expect("write root.vyrn");
    let out = vyrn()
        .current_dir(&*dir)
        .args(["run", "root.vyrn"])
        .env("VYRN_STD", &std_dir)
        .output()
        .expect("vyrn");
    let err = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
    (out.status.code().expect("an exit code"), err)
}

/// A copy of the repository's `std/` files in `dir/std`, for a test that
/// edits std.
fn std_copy(dir: &Path) -> PathBuf {
    let std_dir = dir.join("std");
    let repo_std = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std");
    common::copy_dir(&repo_std, &std_dir);
    std_dir
}

/// A std copy in a scratch directory whose `module` has `from` replaced by
/// `to`, and `vyrn args..` run there with the copy as the std root: its
/// success and standard error.
struct EditedStd(common::Scratch, PathBuf);

impl EditedStd {
    fn new(tag: &str, module: &str, from: &str, to: &str) -> EditedStd {
        let dir = common::scratch(tag);
        let std_dir = std_copy(&dir);
        let file = std_dir.join(format!("{module}.vyrn"));
        let text = std::fs::read_to_string(&file).expect("read the std module");
        assert_eq!(
            text.matches(from).count(),
            1,
            "{module}.vyrn states `{from}` once"
        );
        std::fs::write(&file, text.replace(from, to)).expect("write the std module");
        EditedStd(dir, std_dir)
    }

    fn run(&self, args: &[&str]) -> (bool, String) {
        let out = vyrn()
            .current_dir(&*self.0)
            .args(args)
            .env("VYRN_STD", &self.1)
            .output()
            .expect("vyrn");
        let err = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
        (out.status.success(), err)
    }

    fn lock(&self) -> String {
        std::fs::read_to_string(self.1.join("laws.lock")).expect("read laws.lock")
    }
}

/// A std result clause that loses a conjunct `std/laws.lock` records is
/// refused at the function.
#[test]
fn a_std_result_clause_may_not_weaken() {
    let from = ") -> Int64 where 0 <= value <= xs.length {";
    let to = ") -> Int64 where value >= 0 {";
    let std = EditedStd::new("law-weaker", "sorting", from, to);
    let line = common::line_of(&std.1.join("sorting.vyrn"), "fn lowerBound");
    let (ok, err) = std.run(&["check", "std/sorting.vyrn"]);
    assert!(!ok, "accepted");
    assert_eq!(
        err,
        format!(
            "std/sorting.vyrn:{line}:0: `lowerBound` no longer promises `value <= xs.length`, which \
             `laws.lock` records and a caller outside the build may rest on\n  \
             fix: `vyrn laws accept` records the weaker law\n"
        )
    );
}

/// A deleted std function loses its result clause.
#[test]
fn a_std_function_with_a_result_clause_may_not_go() {
    let (from, to) = ("export fn dedupSorted<", "export fn dedupSortedGone<");
    let (ok, err) =
        EditedStd::new("law-gone", "sorting", from, to).run(&["check", "std/sorting.vyrn"]);
    assert!(!ok, "accepted");
    assert_eq!(
        err,
        "std/sorting.vyrn:0:0: `dedupSorted` no longer promises `strict<O>(value)`, which \
         `laws.lock` records and a caller outside the build may rest on\n  \
         fix: `vyrn laws accept` records the weaker law\n"
    );
}

/// A std parameter clause that gains a conjunct is refused: a caller
/// outside the build proved only the recorded one.
#[test]
fn a_std_parameter_clause_may_not_strengthen() {
    let from = "fn parseFloat64Range(\n    s: String,\n    start: Int64 where value >= 0,";
    let to =
        "fn parseFloat64Range(\n    s: String,\n    start: Int64 where value >= 0 && value < 9,";
    let std = EditedStd::new("law-requires", "numbers", from, to);
    let (ok, err) = std.run(&["check", "std/numbers.vyrn"]);
    assert!(!ok, "accepted");
    assert_eq!(
        err,
        "std/numbers.vyrn:534:0: `parseFloat64Range` requires `value < 9` of `start`, which `laws.lock` \
         does not record and a caller outside the build may not prove\n  \
         fix: `vyrn laws accept` records the stronger requirement\n"
    );
}

/// A stronger std result clause is accepted, and `vyrn laws` records it.
#[test]
fn a_std_result_clause_may_strengthen() {
    let from = ") -> Int64 where 0 <= value <= xs.length {";
    let to = ") -> Int64 where value >= 0 && value <= xs.length && value <= xs.length + 1 {";
    let std = EditedStd::new("law-stronger", "sorting", from, to);
    let (ok, err) = std.run(&["check", "std/sorting.vyrn"]);
    assert!(ok, "refused:\n{err}");
    let (ok, err) = std.run(&["laws"]);
    assert!(ok, "refused:\n{err}");
    let recorded = std.lock().contains("\t-> value <= xs.length + 1\n");
    assert!(recorded, "not recorded");
}

/// `vyrn laws` writes nothing where a law weakens; `vyrn laws accept` does.
#[test]
fn only_accept_records_a_weaker_std_law() {
    let from = ") -> Int64 where 0 <= value <= xs.length {";
    let to = ") -> Int64 where value >= 0 {";
    let std = EditedStd::new("law-accept", "sorting", from, to);
    let before = std.lock();
    let (ok, _) = std.run(&["laws"]);
    assert!(!ok, "vyrn laws recorded a weaker law");
    assert_eq!(std.lock(), before);
    let (ok, err) = std.run(&["laws", "accept"]);
    assert!(ok, "refused:\n{err}");
    assert!(!std.lock().contains("value <= xs.length"), "not recorded");
    assert!(
        std.run(&["check", "std/sorting.vyrn"]).0,
        "refused after accept"
    );
}

/// A std module checked by its bare name from inside the std tree keeps
/// its laws.
#[test]
fn a_std_module_named_from_inside_std_keeps_its_laws() {
    let from = ") -> Int64 where 0 <= value <= xs.length {";
    let to = ") -> Int64 where value >= 0 {";
    let std = EditedStd::new("law-inside", "sorting", from, to);
    let out = vyrn()
        .current_dir(&std.1)
        .args(["check", "sorting.vyrn"])
        .env("VYRN_STD", &std.1)
        .output()
        .expect("vyrn");
    let err = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
    assert!(!out.status.success(), "accepted");
    let line = common::line_of(&std.1.join("sorting.vyrn"), "fn lowerBound");
    let said = format!("sorting.vyrn:{line}:0: `lowerBound` no longer promises");
    assert!(err.starts_with(&said), "{err}");
}

/// The proved module `core/m.vyrn` of a scratch project whose manifest
/// names `core/**` in `proved`, checked once so that `vyrn.lock` records it.
struct Proved(common::Scratch);

impl Proved {
    const MODULE: &'static str =
        "export fn clamp(n: Int64, hi: Int64 where value >= 0) -> Int64 where value >= 0 && value <= hi {
    if n < 0 {
        return 0
    }
    if n > hi {
        return hi
    }
    return n
}
";

    fn new(tag: &str) -> Proved {
        let dir = common::scratch(tag);
        std::fs::create_dir_all(dir.join("core")).expect("create core");
        let manifest = r#"import type { Project } from "std/project"
Project { proved: ["core/**"] }
"#;
        std::fs::write(dir.join("vyrn.von"), manifest).expect("write vyrn.von");
        let p = Proved(dir);
        p.edit("", "");
        assert_eq!(p.check(), (true, String::new()));
        p
    }

    /// Writes the module with `from` replaced by `to`.
    fn edit(&self, from: &str, to: &str) {
        let text = Proved::MODULE.replacen(from, to, 1);
        std::fs::write(self.0.join("core/m.vyrn"), text).expect("write core/m.vyrn");
    }

    fn check(&self) -> (bool, String) {
        let out = vyrn()
            .current_dir(&*self.0)
            .args(["check", "core/m.vyrn"])
            .output()
            .expect("vyrn");
        let err = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
        (out.status.success(), err)
    }

    fn lock(&self) -> String {
        std::fs::read_to_string(self.0.join("vyrn.lock")).expect("read vyrn.lock")
    }
}

/// A proved module's result clause that loses a conjunct `vyrn.lock`
/// records is refused at the function.
#[test]
fn a_proved_result_clause_may_not_weaken() {
    let p = Proved::new("law-proved-weaker");
    p.edit("value >= 0 && value <= hi {", "value >= 0 {");
    assert_eq!(
        p.check(),
        (
            false,
            "core/m.vyrn:1:0: `clamp` no longer promises `value <= hi`, which `vyrn.lock` \
             records and a caller outside the build may rest on\n  \
             fix: `vyrn laws accept` records the weaker law\n"
                .to_string()
        )
    );
}

/// A deleted proved function loses its result clause.
#[test]
fn a_proved_function_with_a_result_clause_may_not_go() {
    let p = Proved::new("law-proved-gone");
    p.edit("export fn clamp(", "export fn clampGone(");
    let (ok, err) = p.check();
    assert!(!ok, "accepted");
    assert!(
        err.starts_with(
            "core/m.vyrn:0:0: `clamp` no longer promises `value >= 0`, which `vyrn.lock` records"
        ),
        "{err}"
    );
}

/// A proved module's parameter clause that gains a conjunct is refused.
#[test]
fn a_proved_parameter_clause_may_not_strengthen() {
    let p = Proved::new("law-proved-requires");
    p.edit(
        "hi: Int64 where value >= 0)",
        "hi: Int64 where value >= 0 && value < 9)",
    );
    assert_eq!(
        p.check(),
        (
            false,
            "core/m.vyrn:1:0: `clamp` requires `value < 9` of `hi`, which `vyrn.lock` does not \
             record and a caller outside the build may not prove\n  \
             fix: `vyrn laws accept` records the stronger requirement\n"
                .to_string()
        )
    );
}

/// A stronger proved result clause is accepted and `vyrn.lock` records it,
/// so that only `vyrn laws accept` takes it back.
#[test]
fn a_proved_result_clause_strengthens_and_the_lock_follows() {
    let p = Proved::new("law-proved-stronger");
    let row = "law:core/m\tclamp\thi: value >= 0\t-> value >= 0\t-> value <= hi\n";
    assert_eq!(p.lock(), row);
    p.edit("value <= hi {", "value <= hi && value <= hi + 1 {");
    assert_eq!(p.check(), (true, String::new()));
    assert!(p.lock().contains("\t-> value <= hi + 1\n"), "not recorded");
    p.edit("", "");
    assert!(!p.check().0, "a recorded result conjunct was lost");
    let out = vyrn()
        .current_dir(&*p.0)
        .args(["laws", "accept"])
        .output()
        .expect("vyrn");
    assert!(out.status.success());
    assert_eq!(p.lock(), row);
}

/// A module the `proved` key does not name, and a project with no `proved`
/// key, read and write no lock.
#[test]
fn an_unproved_module_writes_no_lock() {
    for manifest in [
        r#"import type { Project } from "std/project"
Project { proved: ["core/**"] }
"#,
        r#"import type { Project } from "std/project"
Project {}
"#,
    ] {
        let dir = common::scratch("law-unproved");
        std::fs::write(dir.join("vyrn.von"), manifest).expect("write vyrn.von");
        std::fs::write(dir.join("m.vyrn"), Proved::MODULE).expect("write m.vyrn");
        let out = vyrn()
            .current_dir(&*dir)
            .args(["check", "m.vyrn"])
            .output()
            .expect("vyrn");
        assert!(out.status.success());
        assert!(!dir.join("vyrn.lock").exists(), "{manifest}");
    }
}

/// A std module may import another whose `impl Owned` type has the name of
/// one of its own types: the importer links the method under a renamed type,
/// and reads its stored row by the name its module wrote.
#[test]
fn a_std_impl_method_of_a_renamed_type_reads_its_row() {
    let dir = common::scratch("std-renamed-impl");
    let std_dir = std_copy(&dir);
    let aa = "export type Field = { name: String, n: Int64 }

              impl Owned for Field {
    fn release(consume self) {
                      let nameKept = consume self.name
    }
}

              export fn makeField(s: String) -> Field {
                  return Field { name: s.copy(), n: 1 }
}

              export fn fieldLen(f: Field) -> Int64 {
    return f.n
}
";
    let bb = "import * as a from \"./aa\"

              export type Field = { name: String, line: Int64 }

              export fn both(s: String) -> Int64 {
    let f = a.makeField(s)
                  let g = Field { name: \"x\", line: 2 }
    return a.fieldLen(f) + g.line
}
";
    std::fs::write(std_dir.join("aa.vyrn"), aa).expect("write aa.vyrn");
    std::fs::write(std_dir.join("bb.vyrn"), bb).expect("write bb.vyrn");
    let main = "import { both } from \"std/bb\"

                fn main() -> Int64 {
    print(both(\"hi\"))
    return 0
}
import { print } from \"std/io\"\n";
    std::fs::write(dir.join("main.vyrn"), main).expect("write main.vyrn");
    let out = vyrn()
        .current_dir(&*dir)
        .args(["check", "main.vyrn"])
        .env("VYRN_STD", &std_dir)
        .output()
        .expect("vyrn check");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "refused:
{err}"
    );
}

/// What `vyrn check` prints to standard error for `src`, saved as `main.vyrn`.
fn refused_src(tag: &str, src: &str) -> String {
    let dir = common::scratch(tag);
    std::fs::write(dir.join("main.vyrn"), src).expect("write main.vyrn");
    let out = vyrn()
        .current_dir(&*dir)
        .args(["check", "main.vyrn"])
        .output()
        .expect("vyrn check");
    assert!(!out.status.success(), "accepted");
    String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n")
}

#[test]
fn a_checker_refusal_hides_no_typed_refusal_before_it() {
    let src = "fn f(s: String) -> Int64 {\n    return 1\n}\n\nfn main() -> Int64 {\n    \
               print(f(3))\n    print(g(3))\n    return 0\n}\nimport { print } from \"std/io\"\n";
    assert_eq!(
        refused_src("trap-b8", src),
        "main.vyrn:6:11: `f` argument 1 expects String, found Int64\n\
         main.vyrn:7:11: call to unknown function `g`\n"
    );
}

#[test]
fn a_protocol_refusal_hides_no_typed_refusal_of_its_body() {
    let src = "protocol Sized {\n    fn len(read self) -> Int64\n}\n\n\
               fn f(s: String) -> Int64 {\n    return 1\n}\n\nfn main() -> Int64 {\n    \
               print(f(3))\n    print(\"abcd\".len())\n    return 0\n}\nimport { print } from \"std/io\"\n";
    assert_eq!(
        refused_src("trap-base6", src),
        "main.vyrn:10:11: `f` argument 1 expects String, found Int64\n\
         main.vyrn:11:18: String does not implement protocol `Sized` (needed for `.len(..)`)\n"
    );
}

#[test]
fn a_use_of_a_refused_binding_states_nothing() {
    let src = "fn f(s: String) -> Int64 {\n    return 1\n}\n\nfn main() -> Int64 {\n    \
               let x = g(3)\n    print(x + 1)\n    let y = f(x)\n    let h = x(y)\n    \
               print(h)\n    print(f(4))\n    return 0\n}\nimport { print } from \"std/io\"\n";
    assert_eq!(
        refused_src("trap-err-uses", src),
        "main.vyrn:6:13: call to unknown function `g`\n\
         main.vyrn:11:11: `f` argument 1 expects String, found Int64\n"
    );
}

#[test]
fn a_statement_after_a_refused_one_is_judged() {
    let src = "fn main() -> Int64 {\n    print(g(1))\n    let x = 1\n    x = 2\n    return x\n}\nimport { print } from \"std/io\"\n";
    assert_eq!(
        refused_src("trap-after", src),
        "main.vyrn:2:11: call to unknown function `g`\n\
         main.vyrn:4:5: cannot assign to `x` (declared without `mut`)\n"
    );
}

#[test]
fn a_parse_refusal_spells_the_token_it_found() {
    let src = "fn main() {\n    let = 1\n    f(1 \"a\\{x + 1}b\\n\")\n}\n";
    assert_eq!(
        refused_src("parse-found", src),
        "main.vyrn:2:9: expected identifier, found `=`\n\
         main.vyrn:3:9: expected RParen, found `\"a\\{x + 1}b\\n\"`\n"
    );
}

#[test]
fn an_impl_of_a_foreign_protocol_for_a_foreign_type_is_refused() {
    let src = "impl Show for Int64 {\n    fn toString(self) -> String { return \"\" }\n}\n\n\
               impl Index for String {\n    fn at(read self, i: Int64) -> String { return \"\" }\n}\n\n\
               impl Iterate for Array<Int64> {\n    fn size(read self) -> Int64 { return 0 }\n}\n\n\
               impl Hashable for String {\n    fn hash(self) -> UInt64 { return 0 }\n}\n\n\
               fn main() -> Int64 {\n    return 0\n}\n";
    assert_eq!(
        refused_src("built-in-impl", src),
        "main.vyrn:1:1: `impl Show for Int64` is refused: an impl lives in the package that declares `Show` or the one that declares `Int64`; wrap `Int64` in a record of this package\n\
         main.vyrn:5:1: `impl Index for String` is refused: an impl lives in the package that declares `Index` or the one that declares `String`; wrap `String` in a record of this package\n\
         main.vyrn:9:1: `impl Iterate for Array<Int64>` is refused: an impl lives in the package that declares `Iterate` or the one that declares `Array<Int64>`; wrap `Array<Int64>` in a record of this package\n\
         main.vyrn:13:1: `impl Hashable for String` is refused: an impl lives in the package that declares `Hashable` or the one that declares `String`; wrap `String` in a record of this package\n"
    );
}

#[test]
fn a_type_with_a_length_field_and_an_impl_length_is_refused() {
    let src = "type Bag = { length: Int64 }\n\n\
               impl Length for Bag {\n    fn length(self) -> Int64 {\n        return 1\n    }\n}\n\n\
               fn main() -> Int64 {\n    return 0\n}\n";
    assert_eq!(
        refused_src("length-field-and-impl", src),
        "main.vyrn:3:1: `impl Length for Bag` is refused: `Bag` has a field `length`, and `x.length` reads one or the other\n"
    );
}

#[test]
fn a_generic_type_with_a_length_field_and_an_impl_length_is_refused() {
    let src = "type Bag<T> = { items: Array<T>, length: Int64 }\n\n\
               impl<T> Length for Bag<T> {\n    fn length(self) -> Int64 {\n        return self.length\n    }\n}\n\n\
               fn main() -> Int64 {\n    return 0\n}\n";
    assert_eq!(
        refused_src("generic-length-field-and-impl", src),
        "main.vyrn:3:1: `impl Length for Bag<T>` is refused: `Bag<T>` has a field `length`, and `x.length` reads one or the other\n"
    );
}

#[test]
fn a_generic_impl_eq_comparing_an_unbounded_parameter_is_refused() {
    let src = "type Pair<T> = { a: T, b: T }\n\n\
               impl<T> Eq for Pair<T> {\n    fn eq(self, other: Pair<T>) -> Bool {\n        return self.a == other.a\n    }\n}\n\n\
               fn main() -> Int64 {\n    return 0\n}\n";
    assert_eq!(
        refused_src("generic-eq-unbounded", src),
        "main.vyrn:5:16: `==` on a `T` needs the bound `T: Eq`\n"
    );
}

#[test]
fn equality_of_two_instances_of_a_generic_impl_eq_is_refused() {
    let src = "type Box<T> = { v: T }\n\n\
               impl<T> Eq for Box<T> {\n    fn eq(self, other: Box<T>) -> Bool {\n        return true\n    }\n}\n\n\
               fn main() -> Int64 {\n    let a = Box { v: 1 }\n    let b = Box { v: \"x\" }\n    if a == b {\n        return 1\n    }\n    return 0\n}\n";
    assert_eq!(
        refused_src("generic-eq-instances", src),
        "main.vyrn:12:8: `==`/`!=` needs matching scalar operands, or a type with `impl Eq`, found Box<Int64> and Box<String>\n"
    );
}

#[test]
fn a_map_keyed_by_a_parameter_without_a_hashable_bound_is_refused() {
    let src = "fn keys<K>(m: Map<K, Int64>) -> Int64 {\n    return m.length\n}\n\n\
               fn main() -> Int64 {\n    return 0\n}\n";
    assert_eq!(
        refused_src("map-key-unbounded", src),
        "main.vyrn:1:0: a `Map` key is `String`, an integer, `Bool`, a parameter bounded by `Hashable`, or a record or union with `impl Hashable`, found `K`\n"
    );
}

#[test]
fn a_program_impl_of_from_nat_is_refused() {
    let src = "type N = { x: Int64 }\n\nimpl FromNat for N {\n    fn fromNat(n: Nat) -> N {\n        return N { x: 0 }\n    }\n}\n\n\
               fn main() -> Int64 {\n    return 0\n}\n";
    assert_eq!(
        refused_src("impl-from-nat", src),
        "main.vyrn:3:1: `impl FromNat for N` is refused: a literal builds a value through a natural number, which exists only in proofs until Vyrn has run-time big naturals, and a `N` exists at run time\n"
    );
}

/// Without a std root no island reads the pattern of `=~`, so the core states the
/// grammar's row.
#[test]
fn a_pattern_the_grammar_refuses_is_refused_without_a_std_root() {
    let src = "fn main() -> Int64 {\n    if \"abc\" =~ \"a(b\" {\n        return 1\n    }\n    return 0\n}\n";
    let opts = vyrn_frontend::loader::LoadOptions::default();
    let resolver = vyrn_frontend::loader::DiskResolver;
    let said: Vec<String> = match vyrn_lower::load(src, "main.vyrn", &opts, &resolver, None) {
        Ok(_) => Vec::new(),
        Err(ds) => ds.iter().map(|d| d.render()).collect(),
    };
    assert_eq!(
        said,
        ["line 2: invalid regex `a(b`: a group with no closing `)`"]
    );
}

/// The first line `vyrn build --target wasm` prints for `src`, which the
/// checker accepts.
fn built_src(tag: &str, src: &str) -> String {
    let dir = common::scratch(tag);
    std::fs::write(dir.join("main.vyrn"), src).expect("write main.vyrn");
    let check = vyrn()
        .current_dir(&*dir)
        .args(["check", "main.vyrn"])
        .output();
    assert!(
        check.expect("vyrn check").status.success(),
        "check refused it"
    );
    let out = vyrn()
        .current_dir(&*dir)
        .args(["build", "--target", "wasm", "main.vyrn", "-o", "main.wasm"])
        .output()
        .expect("vyrn build");
    assert!(!out.status.success(), "built");
    let err = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
    err.lines().next().unwrap_or_default().to_string()
}

/// The emitter's refusals of a program the checker accepts. The resource
/// limits (frame, statics, instantiation, shape size) are witnessed in
/// `tests/all/limits.rs`, which reads each number from the code that enforces it.
#[test]
fn the_emitter_refuses_what_the_module_cannot_hold() {
    let host = "export extern fn _start() -> Int64 {\n    return 1\n}\n\n\
                fn main() -> Int64 {\n    return 0\n}\n";
    assert_eq!(
        built_src("dup-export", host),
        "error: duplicate export `_start`"
    );
    let memory = "export extern fn memory() -> Int64 {\n    return 1\n}\n\n\
                  fn main() -> Int64 {\n    return 0\n}\n";
    assert_eq!(
        built_src("memory-export", memory),
        "error: `export extern fn memory` collides with this module's own memory export"
    );
    let library = "fn f() -> Int64 {\n    return 1\n}\n";
    assert_eq!(
        built_src("no-main", library),
        "error: direct backend: program has no `main`"
    );
}

/// Every integer size and `Bool` keys a map, in a generic function too.
#[test]
fn a_map_takes_every_integer_and_bool_as_a_key() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/check/a_map_takes_every_integer_and_bool_as_a_key.vyrn");
    let out = vyrn().arg("run").arg(&root).output().expect("vyrn");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "2 of 3: -128=first 127=three gone two\n\
         2 of 3: 0=first 255=three gone two\n\
         2 of 3: -300=first 300=three gone two\n\
         2 of 3: 1=first 65535=three gone two\n\
         2 of 3: -2000000000=first 7=three gone two\n\
         2 of 3: 1=first 4000000000=three gone two\n\
         2 of 3: -9000000000=first 9000000000=three gone two\n\
         2 of 3: 1=first 18446744073709551615=three gone two\n\
         2 3 2\nhttp 2\n5000 0 4999 12497500\ntrue\n",
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
