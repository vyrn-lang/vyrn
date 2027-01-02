# Refusals

Every rule the compiler refuses a program by, in the order of its table,
`compiler/vyrn-frontend/src/rules.rs`. A name in braces stands for a part of
your program. An example is the simplest program in the test suite whose
refusal states the rule. A row that only names a way out is a `fix:` line
under another rule. The editor shows a rule's name beside its message.

`VYRN_PIN=write` writes this page from the table (the `refusaldoc` test), so
change the table, not the page.

## RedefinesBuiltinType

cannot redefine built-in type `{name}`

[Example](../compiler/vyrn-cli/tests/check/a_type_parameter_cannot_take_the_name_of_array.vyrn)

## TypeDefinedTwice

type `{name}` defined twice

[Example](../compiler/vyrn-cli/tests/check/an_annotated_second_declaration_of_a_name_is_refused.vyrn)

## ReservedName

`{name}` is a reserved name

## FunctionDefinedTwice

function `{name}` defined twice

[Example](../compiler/vyrn-cli/tests/check/two_functions_of_one_name_in_an_impl_are_refused.vyrn)

## FunctionIsType

`{name}` is both a type and a function name

## ImplMissesAssociatedType

`impl {protocol} for {ty}` does not bind the associated type `{name}`: add `type {name} = ..` (protocol `{protocol}` declares it)

[Example](../compiler/vyrn-cli/tests/check/an_associated_type_no_member_names_is_bound_by_the_impl.vyrn)

## AssocIsConst

`{name}` of protocol `{protocol}` is a constant of `{ty}`, not a type

[Example](../compiler/vyrn-cli/tests/check/a_size_of_a_protocol_is_no_type.vyrn)

## AssocIsType

`{name}` of protocol `{protocol}` is a type, not a constant

[Example](../compiler/vyrn-cli/tests/check/a_size_of_a_protocol_is_no_type.vyrn)

## AssocSizeType

`type {name}: {ty}` declares a constant, so it needs an integer type

[Example](../compiler/vyrn-cli/tests/check/a_size_of_a_protocol_is_no_type.vyrn)

## AssocConstNotInteger

`let {name}: {ty}` in an impl must fold to an integer constant of `{ty}`

[Example](../compiler/vyrn-cli/tests/check/row_assoc_const_not_integer.vyrn)

## AssocConstType

`let {name}` has type `{got}`, and protocol `{protocol}` declares `{want}`

[Example](../compiler/vyrn-cli/tests/check/row_assoc_const_type.vyrn)

## AssocConstMissing

`impl {protocol} for {ty}` does not bind `let {name}`

[Example](../compiler/vyrn-cli/tests/check/row_assoc_const_missing.vyrn)

## ImplBindsUndeclaredConst

`impl {protocol} for {ty}` binds `let {name}`, which protocol `{protocol}` does not declare

[Example](../compiler/vyrn-cli/tests/check/row_impl_binds_undeclared_const.vyrn)

## ImplBindsUndeclaredType

`impl {protocol} for {ty}` binds `type {name}`, which protocol `{protocol}` does not declare

[Example](../compiler/vyrn-cli/tests/check/a_prelude_protocol_impl_binds_no_other_type.vyrn)

## ImplMissesProjection

`impl {protocol} for {ty}` does not provide the projection `{want}`, which protocol `{protocol}` declares: a protocol's members are all required

[Example](../compiler/vyrn-cli/tests/check/a_missing_or_mismatched_projection_is_a_conformance_error_1.vyrn)

## ProjectionMismatchesProtocol

projection `{name}` does not match protocol `{protocol}`: it declares `{want}`, this provides `{got}`

[Example](../compiler/vyrn-cli/tests/check/a_missing_or_mismatched_projection_is_a_conformance_error_3.vyrn)

## ImplMissesMethod

`impl {protocol} for {ty}` does not provide `{want}`, which protocol `{protocol}` declares: a protocol's methods are all required, so anything holding a `T: {protocol}` may call it

[Example](../compiler/vyrn-cli/tests/check/a_prelude_protocol_impl_provides_every_method.vyrn)

## UnionNotForwarded

`impl {protocol} for {ty}` writes no member, so each call would go to the type `{ty}` holds, and {why}; write the members

[Example](../compiler/vyrn-cli/tests/check/a_union_takes_no_impl_a_member_lacks.vyrn)

## AnyNoProtocol

`any {p}` names no protocol: `any` stands before a protocol, and there is no protocol `{p}`

[Example](../compiler/vyrn-cli/tests/check/an_any_protocol_needs_members_that_tell_no_type.vyrn)

## AnyInUnion

`any {p}` is no case of a union: a value of a type with an impl of `{p}` could be either

- Fix: write `any {p}` alone, and `impl {p}` for the other types

[Example](../compiler/vyrn-cli/tests/check/an_any_protocol_needs_members_that_tell_no_type.vyrn)

## AnyUnfit

`any {p}` cannot be a type: {through}{why}, and a call on an `any {p}` does not know which type it holds

- Fix: take a type parameter, `<T: {p}>`, where one type at a time is enough
- Fix: declare a union of the types, `type U = A | B`, and match on it

[Example](../compiler/vyrn-cli/tests/check/an_any_protocol_needs_members_that_tell_no_type.vyrn)

## AnyHolds

`any {p}` cannot hold every value given to it: {why}

- Fix: return what changes from a member that takes `self` or `consume self`

[Example](../compiler/vyrn-cli/tests/check/an_any_protocol_holds_no_member_that_changes_it_and_waits.vyrn)

## MethodMismatchesProtocol

`{head}` does not match protocol `{protocol}`: it declares `{want}`, this provides `{got}`

[Example](../compiler/vyrn-cli/tests/check/a_known_protocols_impl_takes_the_declared_capabilities_3.vyrn)

## ImplDemandsMore

`{head}` demands more of an argument than `{protocol}.{member}` does: an impl may read where the protocol consumes, never the reverse

[Example](../compiler/vyrn-cli/tests/check/a_known_protocols_impl_takes_the_declared_capabilities_2.vyrn)

## ImplAdmitsLess

`{head}` takes a `{param}` in `{member}` that may do less than `{protocol}.{member}` promises its caller: its `effects` clause lacks {less}

- Fix: add the missing effects, or leave the clause out to have the protocol's

[Example](../compiler/vyrn-cli/tests/check/an_impl_admits_no_less_than_its_protocol.vyrn)

## ImplStatesMore

`{head}` states effects of `{member}` that `{protocol}.{member}` rules out for its callers: {more}

- Fix: take them out of the clause, or leave the clause out to have the protocol's

[Example](../compiler/vyrn-cli/tests/refusals/r412_an_impl_that_states_more_effects.vyrn)

## ImplMethodUndeclared

`{head}` provides `{sig}`, which protocol `{protocol}` does not declare: dispatch knows only a protocol's own method names, so this one is reachable from nowhere; {fix}

[Example](../compiler/vyrn-cli/tests/check/a_prelude_protocol_impl_declares_no_other_method.vyrn)

## ImplUnknownProtocol

`impl {protocol} for {ty}`: there is no protocol named `{protocol}`; declare it with `protocol {protocol} {{ .. }}` or import it

[Example](../compiler/vyrn-cli/tests/check/an_impl_of_an_undeclared_protocol_is_refused.vyrn)

## ImplLacksRequired

`{head}` needs `impl {required} for {ty}`: protocol `{protocol}` requires `{required}`, so a `T: {protocol}` bound grants its members

[Example](../compiler/vyrn-cli/tests/check/a_number_type_has_every_operator_num_grants.vyrn)

## ImplLacksTheorem

`{head}` needs `theorem {theorem} {{ .. }}`: protocol `{protocol}` states `{theorem}`, and each impl proves it of its type

[Example](../compiler/vyrn-cli/tests/refusals/r374_an_impl_without_a_theorem_its_protocol_states.vyrn)

## ImplProvesUnstated

protocol `{protocol}` states no theorem `{theorem}`: an impl proves only the theorems its protocol states

[Example](../compiler/vyrn-cli/tests/refusals/r375_an_impl_proves_a_theorem_its_protocol_does_not_state.vyrn)

## ClauseBoundNotParam

`{name}`'s clause names a bound on `{tp}`, which is no type parameter of `{name}`: a clause's bound is met or not at each call, by the type there

[Example](../compiler/vyrn-cli/tests/refusals/r378_a_clause_bound_names_a_type_parameter.vyrn)

## ClauseGuardsDiffer

the `where` clauses of `{name}` hold under different bounds, and one function has one: write the same `K: Bound =>` on each, or move a rule to a function of its own

[Example](../compiler/vyrn-cli/tests/check/the_guards_of_one_result_differ.vyrn)

## ClauseBoundUnknown

`{name}`'s clause holds where a type meets `{b}`, and `{b}` is no protocol, so no type meets it

[Example](../compiler/vyrn-cli/tests/refusals/r379_a_clause_bound_names_a_protocol.vyrn)

## ClausePrivateField

`{name}` is public, and its clause names `{ty}`'s private field `{field}`, which its callers cannot read: state the clause with a public predicate of `{ty}`'s module, and prove there the theorems callers need

[Example](../compiler/vyrn-cli/tests/check/a_public_clause_names_no_private_field.vyrn)

## FieldPrivate

`{ty}`'s field `{field}` is private to the module that declares `{ty}`, so this module cannot {verb} it: mark the field `export`, or call a function `{ty}`'s module exports

[Example](../compiler/vyrn-cli/tests/refusals/r380_a_private_field_read_from_another_module.vyrn)

## ImplHeadCollides

`{head}` collides with `{prev}` (line {prev_line}): a call picks an impl of `{protocol}` by the type constructor, and by the operand where the protocol lets it differ, and the two answer one call; write one generic impl (`{whole}`) to cover every instantiation

[Example](../compiler/vyrn-cli/tests/check/two_modules_cannot_implement_one_protocol_for_one_type.vyrn)

## ImplPart

`{head}` is refused: how a value is released, copied or used up is stated once, for every type argument; write `{whole}`

[Example](../compiler/vyrn-cli/tests/check/a_release_is_stated_for_each_type_argument.vyrn)

## ImplUnsupported

`impl {protocol} for {ty}` is not supported: {why}

[Example](../compiler/vyrn-cli/tests/check/an_equality_of_a_tuple_reads_its_parts.vyrn)

## NoMain

no `main` function found

## MainSignature

`main` must have signature `fn main() -> Int64`

## ExternTakesFn

an `extern` function may not take a `fn`-typed parameter

[Example](../compiler/vyrn-cli/tests/check/extern_cannot_take_fn_param.vyrn)

## GenTakesFn

a `gen fn` may not take a `fn`-typed parameter in v1

## ExternReturnsFn

an `extern` function may not return a function value (closures do not cross the host boundary)

## GenReturnsFn

a `gen fn` may not return a function value

## ProjectionOneReturn

projection `{name}` must end with exactly one `return <place>`: a projection is inlined at the access site, so it has one exit

[Example](../compiler/vyrn-cli/tests/check/a_projection_yields_once_and_last.vyrn)

## ProjectionUsesTry

projection `{name}` uses `?`, which returns: a projection is inlined at the access site, so there is no frame to return from. Check the condition and `panic` instead.

[Example](../compiler/vyrn-cli/tests/check/a_projection_may_not_propagate_with_a_question_mark.vyrn)

## ProjectionReturnsValue

projection `{name}` returns a value, not a place: a `read`/`modify` result must be a field or element of `self`; a projection that computes a new value is an ordinary `fn` returning `-> T`

[Example](../compiler/vyrn-cli/tests/check/a_projection_must_yield_a_place_not_a_value.vyrn)

## OwnProjectionOfProtocol

`{ty}.{name}` is refused: `{name}` is a projection of `{protocol}`, whose syntax reads it; declare it in `impl {protocol} for {ty}`

[Example](../compiler/vyrn-cli/tests/check/a_projection_of_a_type_only_reads_a_part.vyrn)

## OptionalProjectionSugarName

`{name}` is dispatched by sugar that consumes a place unconditionally: an optional projection needs a name of its own. An index that may miss returns the entry of a map it holds: `return self.m[k]`

[Example](../compiler/vyrn-cli/tests/check/the_sugar_names_cannot_be_optional.vyrn)

## OptionalProjectionReadSelf

optional projection `{name}` must take `read self`: the hit is a borrow the `if let` arm reads, and nothing writes through a miss

[Example](../compiler/vyrn-cli/tests/check/an_optional_projection_must_take_read_self.vyrn)

## OptionalProjectionShape

optional projection `{name}` must hold one `if <miss> {{ return None }}` and end with `return Some(<place>)`: one prologue, one decision, and statements after the decision run only on the hit

[Example](../compiler/vyrn-cli/tests/check/an_optional_projection_needs_its_shape.vyrn)

## OptionalProjectionReturnsValue

optional projection `{name}` answers `Some` of a value, not of a place: the hit must be a field or element of `self`; a computed value is an ordinary `fn` returning `-> Option<T>`

[Example](../compiler/vyrn-cli/tests/check/an_optional_projection_answers_a_place_not_a_value.vyrn)

## ProjectionForeignRoot

projection `{name}` returns a place rooted at `{root}`, which the access site does not own: a projection may only return a place inside `self`, a parameter, or a prologue `let` that borrows from one

[Example](../compiler/vyrn-cli/tests/check/a_projection_may_not_yield_somebody_elses_place.vyrn)

## PickedAfterCall

this call changes an element that an `if` picks, and an argument before it makes a call: bind that argument to a name first

[Example](../compiler/vyrn-cli/tests/check/a_call_before_a_picked_place_is_bound_first.vyrn)

## DuplicateBlockName

duplicate {noun} name {name:?} (already declared on line {prev})

[Example](../compiler/vyrn-cli/tests/check/duplicate_bench_names_are_rejected.vyrn)

## MapKeyFloat

`{key}` holds a float, and a `Map` key must hash and compare by equality: `NaN != NaN`, and `+0.0 == -0.0` would hash apart

[Example](../compiler/vyrn-cli/tests/check/an_implied_impl_needs_every_field_and_reads_it.vyrn)

## MapKeyNeedsEq

`{key}` owns heap or a payload, so a `Map` compares its keys through `impl Eq for {key}`, which it lacks

## OptionalPlaceTested

an optional place is tested for its hit: write `if let Some(x) = ..{name}(..)`; the miss is the `else` arm

## OptionalPlaceRead

an optional place is read where it is tested: write `if let Some(x) = ..{method}(..)`, or reach for the copying reader when the value must outlive the test

## ProjectionArity

projection `{name}` expects {want} argument(s) besides `self`, got {got}

## ProjectionArgType

projection `{name}` argument is {got}, expected {want}

## EmptyRefinement

no string matches the patterns of `{name}`, so no value of it exists

[Example](../compiler/vyrn-cli/tests/check/a_refinement_no_string_satisfies_is_refused.vyrn)

## ConstFailsPredicate

{cv} does not satisfy `{name}` (predicate `where {pred}` is false)

[Example](../compiler/vyrn-cli/tests/check/validated_global_rejects_provably_invalid_constant.vyrn)

## ConstFailsRule

{cv} does not satisfy `{rule}` of `{name}` (`{pred}` is false)

[Example](../compiler/vyrn-cli/tests/check/a_constant_that_fails_a_named_rule_names_it.vyrn)

## ConstUndecided

consteval cannot decide whether {cv} satisfies `{name}` (predicate `where {pred}`)

[Example](../compiler/vyrn-cli/tests/check/row_const_undecided.vyrn)

## ValueFailsPredicate

this value does not satisfy `{name}` (predicate `where {pred}` is false)

[Example](../compiler/vyrn-cli/tests/check/structural_record_into_predicated_named_is_auto_checked_2.vyrn)

## ValueFailsRule

this value does not satisfy `{rule}` of `{name}` (`{pred}` is false)

## InterpolationFailsPredicate

"{witness}" (a possible value of this interpolation) does not satisfy `{name}` (predicate `where {pred}` is false)

[Example](../compiler/vyrn-cli/tests/check/an_interpolation_into_a_lookaround_type_has_a_witness.vyrn)

## GenOnlyType

the `{name}` type is only available during generation

## SelfNotType

`Self` names the implementing type only in a protocol's members

[Example](../compiler/vyrn-cli/tests/check/self_outside_a_protocol_is_no_type_1.vyrn)

## CtorUnbounded

`{tp}<_>` needs a constructor protocol bound: the bound's impl names the hole

[Example](../compiler/vyrn-cli/tests/refusals/r134_a_constructor_parameter_with_no_bound.vyrn)

## CtorNoHead

cannot infer `{tp}`: `{ty}` is a record shape, not an application of a constructor; annotate it

[Example](../compiler/vyrn-cli/tests/refusals/r139_a_constructor_argument_that_applies_no_constructor.vyrn)

## CtorArity

`{tp}` is a constructor parameter and takes exactly one type argument

[Example](../compiler/vyrn-cli/tests/refusals/r135_a_constructor_parameter_without_its_argument.vyrn)

## CtorBareImpl

`impl {protocol} for {ty}` names no hole: write `{ty}<_>`

[Example](../compiler/vyrn-cli/tests/refusals/r136_a_constructor_impl_head_with_no_hole.vyrn)

## CtorImplHoles

`impl {protocol} for {ty}` needs exactly one `_`

[Example](../compiler/vyrn-cli/tests/refusals/r137_a_constructor_impl_head_with_no_hole_among_its_arguments.vyrn)

## CtorMixedProtocol

`{name}` in constructor protocol `{protocol}` must take `self: Self<..>` or no receiver

[Example](../compiler/vyrn-cli/tests/refusals/r138_a_constructor_protocol_member_with_an_untyped_receiver.vyrn)

## StaticAmbiguous

`{ty}.{name}(..)` is ambiguous: protocols `{first}` and `{second}` both give `{ty}` a static `{name}`

[Example](../compiler/vyrn-cli/tests/refusals/r140_a_static_call_two_protocols_supply.vyrn)

## UnknownType

unknown type `{n}`

[Example](../compiler/vyrn-cli/tests/check/a_use_of_unsized_int_is_an_unknown_type.vyrn)

## CaseOfSum

`{n}` is a case of `{sum}`, and a type names the whole: write `{sum}`

[Example](../compiler/vyrn-cli/tests/check/a_case_of_option_is_no_type_of_its_own.vyrn)

## UnfixedNamed

`{name}` is fixed by no parameter, so only a clause may name it

[Example](../compiler/vyrn-cli/tests/check/a_body_that_names_an_unfixed_type_parameter_is_refused.vyrn)

## GenericNeedsArgs

`{n}` is generic; write `{n}<...>` with type arguments

[Example](../compiler/vyrn-cli/tests/check/a_default_type_needs_no_default_of_its_own.vyrn)

## KindMismatch

argument {i} of `{name}` is {got}, and the parameter is {want}

[Example](../compiler/vyrn-cli/tests/check/a_constant_argument_to_a_type_parameter_is_refused.vyrn)

## ConstOutOfRange

`{arg}` does not fit `{ty}`, the type of the constant `{tp}`

[Example](../compiler/vyrn-cli/tests/check/row_const_out_of_range.vyrn)

## ConstAsType

`{name}` is a constant parameter, not a type

[Example](../compiler/vyrn-cli/tests/check/row_const_as_type.vyrn)

## ConstDivZero

`{arg}` divides by zero in this instance

[Example](../compiler/vyrn-cli/tests/check/row_const_div_zero.vyrn)

## DefaultNotTrailing

`{tp}` has no default, but an earlier parameter has one: defaults trail

[Example](../compiler/vyrn-cli/tests/check/row_default_not_trailing.vyrn)

## ConstNotParam

`{name}` in a constant is no constant parameter in scope

[Example](../compiler/vyrn-cli/tests/check/row_const_not_param.vyrn)

## KindNotInteger

`{tp}` is bounded by `{kind}`, which is no protocol and no integer type with a `where` clause

[Example](../compiler/vyrn-cli/tests/check/row_kind_not_integer.vyrn)

## ConstUnequal

`{got}` is not `{want}`: their normal forms differ, and a type does not read facts

[Example](../compiler/vyrn-cli/tests/check/row_const_unequal.vyrn)

## ConstOnlyUnderArithmetic

cannot infer `{tp}` of `{name}`: it appears only under arithmetic; write it at the call

[Example](../compiler/vyrn-cli/tests/check/row_const_only_under_arithmetic.vyrn)

## TypeArity

`{name}` takes {want} type argument(s), got {got}

[Example](../compiler/vyrn-cli/tests/check/row_needs_field.vyrn)

## ValueArgNotName

`{name}` depends on the value of a name, and `{arg}` is not a name; bind it first

[Example](../compiler/vyrn-cli/tests/refusals/r125_a_value_argument_that_is_no_name.vyrn)

## ValueArgNotRead

`{ty}` names `{name}`; a parameter's value type names a `read` or `modify` parameter before it, and a result's a `read` one

[Example](../compiler/vyrn-cli/tests/refusals/r126_a_result_value_type_over_a_modify_parameter.vyrn)

## ValueFieldUnproved

`{ty}`'s rule states a field's value type, which no build checks: {why}

[Example](../compiler/vyrn-cli/tests/check/a_field_write_breaks_a_field_value_type.vyrn)

## ValueArgNotField

`{ty}` names `{name}`, and a field's value type names another field of its record

[Example](../compiler/vyrn-cli/tests/refusals/r152_a_field_value_type_names_no_field.vyrn)

## ValueTypePlace

`{name}` depends on a value, so `{ty}` is the whole type of a parameter, a result or a `let`

[Example](../compiler/vyrn-cli/tests/refusals/r128_a_value_type_inside_another_type.vyrn)

## LetValueType

the value type's rule takes a value of {want} here, and this value is {got}

[Example](../compiler/vyrn-cli/tests/refusals/r199_a_let_map_key_of_another_type.vyrn)

## ValueConstruct

`{name}` depends on a value, so its construction writes each argument: `{form}`

[Example](../compiler/vyrn-cli/tests/refusals/r129_a_construction_of_a_value_type.vyrn)

## ValueConstructKind

`{name}` takes a value of a protocol kind, whose associated type no signature names, so it has no constructor: a `let` of the type checks a value

[Example](../compiler/vyrn-cli/tests/refusals/r367_a_construction_of_a_protocol_kind_value_type.vyrn)

## FieldGrows

`{name}` has no end: field `{field}` holds `{held}`, so each `{name}` holds another one with a new argument in place of `{param}`

[Example](../compiler/vyrn-cli/tests/check/a_type_that_grows_is_refused.vyrn)

## TypeGrows

`{name}` has no end: it holds `{held}`, so each `{name}` holds another one with a new argument in place of `{param}`

## TransformerBaseNotRecord

the transformer's base must be a record type

## TransformerFieldMissing

field `{k}` is not in the transformer's base record

[Example](../compiler/vyrn-cli/tests/check/rejects_unknown_transformer_key.vyrn)

## MergeTuple

`Merge` joins two records by the names of their fields, and a tuple's parts have none

[Example](../compiler/vyrn-cli/tests/check/a_tuple_has_no_rule_and_no_wire_form.vyrn)

## MergeNeedsRecords

`Merge` requires two record types

## PartialNeedsRecord

`Partial` requires a record type

## MapKeyNeedsHashable

`{key}` can be a `Map` key once it declares the obligation: `impl Hashable for {key}`; equal values must return equal hashes

[Example](../compiler/vyrn-cli/tests/check/a_key_with_its_own_eq_writes_its_hash.vyrn)

## MapKeyPart

`{key}` can be a `Map` key once every part of it can, and `{part}` inside it has no `Hashable`

[Example](../compiler/vyrn-cli/tests/check/a_store_into_a_refused_binding_says_nothing_more.vyrn)

## MapKeyType

a `Map` key is `String`, an integer, `Bool`, a parameter bounded by `Hashable`, or a record or union with `impl Hashable`, found `{key}`

## FnTypeTakesFn

a function type may not take another function value

[Example](../compiler/vyrn-cli/tests/check/fn_types_still_rejected_where_illegal_1.vyrn)

## DefaultMismatch

{where_} defaults to {vty}, but is declared `{ty}`

[Example](../compiler/vyrn-cli/tests/check/a_default_must_have_the_members_declared_type.vyrn)

## FnTypeWhere

a function type cannot carry a `where` predicate

[Example](../compiler/vyrn-cli/tests/check/fn_types_still_rejected_where_illegal_2.vyrn)

## RuleNameTaken

`{ty}` has two rules or a rule and a field named `{name}`, and a failure names one: give the rule a name of its own

[Example](../compiler/vyrn-cli/tests/check/two_rules_of_one_name_are_refused.vyrn)

## DuplicateField

duplicate field `{field}` in record `{record}`

[Example](../compiler/vyrn-cli/tests/check/a_record_field_is_declared_once.vyrn)

## GenericRefinement

`{name}` is a refinement type, so it takes no type parameter `{param}`: declare one refinement type for each base

[Example](../compiler/vyrn-cli/tests/check/a_refinement_type_takes_no_type_parameter.vyrn)

## UnionMember

`{m}` cannot be a member of this union: the members are declared records with different names, or scalar refinement types, or unions of them

[Example](../compiler/vyrn-cli/tests/check/a_union_of_two_instances_of_a_record_is_refused.vyrn)

## UnionBases

a union's members share one base, but `{a}` is over `{ab}` and `{b}` over `{bb}`

[Example](../compiler/vyrn-cli/tests/check/literal_types_over_two_bases_are_refused.vyrn)

## RecordWhere

a record type cannot have a `where` clause

[Example](../compiler/vyrn-cli/tests/check/a_derived_record_cannot_have_a_where_clause.vyrn)

## NotRecord

`{name}` does not resolve to a record

[Example](../compiler/vyrn-cli/tests/check/a_derived_type_chain_past_its_depth_limit_does_not_resolve.vyrn)

## FailureUnread

this `{ty}` may hold a failure of type `{failure}` that nothing reads

- Fix: `?` after the call, to hand the failure to the caller
- Fix: `match` or `if let`, to handle it here
- Fix: `let _ = ..`, to ignore it

[Example](../compiler/vyrn-cli/tests/check/a_dropped_failure_is_refused.vyrn)

## AnnotationKind

`@{name}` names no record type and no `gen fn`: an annotation names an imported one

[Example](../compiler/vyrn-cli/tests/check/an_annotation_names_a_record_type.vyrn)

## AnnotationLocal

`@{name}` is declared here or by the language: an annotation names an imported record type

[Example](../compiler/vyrn-cli/tests/check/an_annotation_names_an_imported_type.vyrn)

## AnnotationArgs

`@{name}` is a record type: write its fields as `@{name} {{ .. }}`

[Example](../compiler/vyrn-cli/tests/check/an_annotation_record_is_written_with_braces.vyrn)

## AnnotationFieldType

`{name}` cannot be an annotation: its field `{field}` holds `{ty}`, which has no JSON form, and a generator reads an annotation by `fromJson`

[Example](../compiler/vyrn-cli/tests/check/an_annotation_field_has_a_json_form.vyrn)

## AnnotationNotConstant

field `{field}` of `@{name}` is no constant: an annotation holds literals, and options, variants, arrays, maps and records of them

[Example](../compiler/vyrn-cli/tests/check/an_annotation_holds_literals.vyrn)

## AnnotationMember

`@{name}` sits on `{member}`, which is no field or variant of `{decl}`

[Example](../compiler/vyrn-cli/tests/check/an_annotation_sits_on_a_member_of_its_declaration.vyrn)

## AnnotationGenOnMember

`@{name}` runs a generator, so it sits on a `type` declaration alone

[Example](../compiler/vyrn-cli/tests/check/a_generator_annotation_does_not_sit_on_a_function.vyrn)

## AnnotationGenSignature

`gen fn {name}` annotates nothing: an annotation's generator takes a `TypeCode` and a `ModuleInterface` first

[Example](../compiler/vyrn-cli/tests/check/an_annotation_generator_takes_a_type_code_and_an_interface_first.vyrn)

## AnnotationConstArgs

`@{name}(..)` takes compile-time constants: string, integer or boolean literals

[Example](../compiler/vyrn-cli/tests/check/a_generator_annotation_takes_constants.vyrn)

## AnnotationWroteExport

`@{name}` wrote an `export`: what an annotation writes takes its declaration's visibility

[Example](../compiler/vyrn-cli/tests/check/an_annotation_takes_its_declarations_visibility.vyrn)

## AnnotationWroteAnnotation

`@{name}` wrote an annotation: generated code holds none, so a module generates in one round

[Example](../compiler/vyrn-cli/tests/check/generated_code_holds_no_annotation.vyrn)

## AnnotationUnread

no generator reads `@{name}`: the module that declares it exports none that reflects a module, and none of its generators annotates this declaration or one that names it

[Example](../compiler/vyrn-cli/tests/check/an_annotation_on_a_function_needs_a_reflection.vyrn)

## AnnotationUnlisted

no generator reads `@{name}`: a reflection lists a module's exports, and `{decl}` is private

[Example](../compiler/vyrn-cli/tests/check/an_annotation_on_a_private_function_is_unread.vyrn)

## AnnotationWroteTwice

`@{name}` writes `{other}`, which line {line} declares already

[Example](../compiler/vyrn-cli/tests/check/an_annotation_writes_no_name_its_module_declares.vyrn)

## ValidatedBaseNotScalar

`{name}` must have a scalar base (Int64, sized int, Float64, Bool, or String)

[Example](../compiler/vyrn-cli/tests/check/a_refinement_alias_needs_a_scalar_base.vyrn)

## AliasLoop

`{name}` names itself, so it is no type: write the type it stands for

[Example](../compiler/vyrn-cli/tests/check/an_alias_may_not_name_itself.vyrn)

## AliasOfRule

`{name}` names `{base}`, which has a `where` of its own: use `{base}`, or write the base of `{base}` and a `where`

[Example](../compiler/vyrn-cli/tests/check/an_alias_may_not_name_itself.vyrn)

## PredicateCalls

{kind} predicate for `{name}` may call only a `-> Bool` function of its own module, passing its binds

[Example](../compiler/vyrn-cli/tests/check/rejects_predicate_with_call.vyrn)

## PredicateImpure

the predicate for `{name}` is not comptime-pure: it calls {chain}, which {reason}

[Example](../compiler/vyrn-cli/tests/check/a_function_a_predicate_calls_is_comptime_pure.vyrn)

## PredicateNotBool

{kind} predicate for `{name}` must be Bool, found {pty}

[Example](../compiler/vyrn-cli/tests/check/a_refinement_predicate_must_be_bool.vyrn)

## ExternParamType

extern fn `{func}` parameter `{param}` has type {ty}, which cannot cross the JS boundary (allowed: Int64, sized ints, Float64, Float32, Bool, String, Array<UInt8>)

[Example](../compiler/vyrn-cli/tests/check/extern_rejects_non_abi_types_1.vyrn)

## ExternReturnType

extern fn `{name}` returns {ret}, which cannot cross the JS boundary (allowed: Int64, sized ints, Float64, Float32, Bool, String, Array<UInt8>, Unit)

[Example](../compiler/vyrn-cli/tests/check/an_extern_result_must_cross_the_js_boundary.vyrn)

## GlobalUnit

cannot bind module state `{name}` to a Unit value

[Example](../compiler/vyrn-cli/tests/check/module_state_cannot_bind_a_unit_value.vyrn)

## ScopedState

`{ty}` may not be module state: it holds a `Scoped` value, which stays in the scope that made it, and module state outlives every scope

[Example](../compiler/vyrn-cli/tests/check/module_state_may_not_be_a_stream.vyrn)

## SettingType

the setting `{name}` has type {ty}, and a build can write only a `Bool`, an integer or a member with no fields of a union

[Example](../compiler/vyrn-cli/tests/check/a_setting_of_text_is_refused.vyrn)

## SettingDefault

the default of the setting `{name}` is not a constant: write `true`, `false`, an integer or the name of a member with no fields

[Example](../compiler/vyrn-cli/tests/check/a_default_of_a_setting_is_a_constant.vyrn)

## InitMismatch

`{name}` declared {declared} but initializer is {vty}

[Example](../compiler/vyrn-cli/tests/check/module_state_initializer_has_the_declared_type.vyrn)

## RegionEscape

cannot store a heap value into `{name}`, which outlives the enclosing `region` (it would dangle when the region frees). Move `{name}` inside the region, or compute a non-heap result to carry out.

[Example](../compiler/vyrn-cli/tests/check/rejects_heap_escaping_region_via_push.vyrn)

## RegionConsume

cannot hand a heap value to argument {arg} of `{callee}`, which is `consume`, inside a `region`. The region frees the value at its closing brace, so the callee cannot own it. Move the call out of the region, or pass a value that holds no heap.

[Example](../compiler/vyrn-cli/tests/refusals/r33_region_consume_escapes.vyrn)

## IntLiteralOverflow

integer literal {n} exceeds Int64's maximum (9223372036854775807); only `UInt64` can hold it: annotate the binding (`let x: UInt64 = ...`)

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## InferNone

cannot infer the type of `None`; add an annotation (e.g. `let x: Option<Int64> = None;`)

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## InferBinding

cannot infer the type of `{name}`; add an annotation

## ArrayLiteralNotArray

`[]` is an array literal, but {ty} is not an array type

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## LiteralLength

`{ty}` takes {takes} elements, and this literal has {has}

[Example](../compiler/vyrn-cli/tests/check/a_literal_of_another_length_is_no_value_of_a_fixed_one.vyrn)

## InferEmptyArray

cannot infer the element type of `[]`; annotate it, e.g. `let a: Array<Int64> = [];`

[Example](../compiler/vyrn-cli/tests/check/an_array_literal_grows_only_to_its_own_elements.vyrn)

## ArrayElementMismatch

array elements must share a type: expected {elem_ty}, found {t}

[Example](../compiler/vyrn-cli/tests/check/disagreeing_fields_report_the_mismatch_1.vyrn)

## MapLiteralNotMap

`[:]` is a map literal, but {ty} is not a map type

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## InferEmptyMap

cannot infer the type of `[:]`; annotate it, e.g. `let m: Map<String, Int64> = [:];`

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## MapLiteralKeyMismatch

the map is keyed by {key_ty}, but this key is {kt}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## MapValueMismatch

map values must share a type: expected {val_ty}, found {vt}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## LambdaNeedsFnType

a lambda `x -> ..` needs a function type from context: pass it to a `fn`-typed parameter, or write its parameter types (e.g. `let f = (x: Int64) -> x * 2`)

[Example](../compiler/vyrn-cli/tests/check/a_lambda_writes_its_parameter_types.vyrn)

## GenericNeedsFnType

`{name}` is generic, and nothing here says which types it takes: pass it to a `fn`-typed parameter, or annotate the binding (e.g. `let f: fn(Int64) -> Int64 = {name}`)

[Example](../compiler/vyrn-cli/tests/check/a_generic_function_needs_a_function_type_to_be_a_value.vyrn)

## LambdaParamType

the lambda writes `{name}: {t}`, but the function type it is used as passes {pty}

[Example](../compiler/vyrn-cli/tests/check/a_lambda_writes_its_parameter_types.vyrn)

## RecordFailsPredicate

`{name} {{ .. }}` violates `where {pred}`

[Example](../compiler/vyrn-cli/tests/check/cross_field_record_predicate_2.vyrn)

## InferRecordParam

cannot infer type parameter `{tp}` of `{name}`; no field value determines it, so annotate the binding (e.g. `let x: {name}<{shape}> = {name} {{ .. }}`)

[Example](../compiler/vyrn-cli/tests/check/a_literal_that_settles_nothing_names_the_annotation_1.vyrn)

## TryOutsideFn

`?` can only be used inside a function

## TryReturn

`?` needs the function to return a type that implements `Fallible`, but it returns {ret}

[Example](../compiler/vyrn-cli/tests/check/rejects_question_mark_when_function_returns_scalar.vyrn)

## TryFailureMismatch

`?` propagates the failure {failure}, but the function returns {ret}, whose failure is {rf}

[Example](../compiler/vyrn-cli/tests/refusals/r217_a_try_whose_failure_the_result_cannot_take.vyrn)

## TryOperand

`?` needs a type that implements `Fallible`, found {other}

## TryUnitFailure

`?` propagates a failure of `Unit`, which has no value to hand on, but the function returns {ret}, whose failure carries one

[Example](../compiler/vyrn-cli/tests/refusals/r218_a_try_whose_unit_failure_the_result_cannot_carry.vyrn)

## MatchScrutinee

`{form}` reads a union, a record, an integer, a Bool or a String, found {sty}

[Example](../compiler/vyrn-cli/tests/check/a_range_no_value_reaches_is_refused.vyrn)

## PatternLiteral

the literal {l} never matches a value of type {sty}

[Example](../compiler/vyrn-cli/tests/check/a_key_no_keyboard_has_is_refused.vyrn)

## BlockArmAsValue

a `match` used as a value has single-expression arms; a block arm needs statement position

## BlockArmOutsideFn

a block arm needs a function body around it

## DefaultOperand

`??` works on an Option or a Result, not on {sty}: `match` names the variant to fall back on

## NotAVariant

`{vname}` is not a variant of {sty}

[Example](../compiler/vyrn-cli/tests/check/rejects_wrong_pattern_for_scrutinee.vyrn)

## AnyMatched

a pattern cannot ask which type a value of {ty} holds: any type with an impl of `{p}` may be in it

- Fix: add a member to `{p}` that answers what the arms do
- Fix: declare a union of the types, `type U = A | B`, and match on it

[Example](../compiler/vyrn-cli/tests/check/a_match_asks_no_type_of_an_any_protocol.vyrn)

## VariantNotImported

`{vname}` is a variant of `{ty}`, which this module does not import: add `import {{ {name} }} from "{module}"`

[Example](../compiler/vyrn-cli/tests/refusals/r100_a_variant_of_an_enum_the_module_does_not_import.vyrn)

## MemberOfAnotherModule

the `{vname}` this module names is not the one {sty} holds, which "{module}" declares: name that one, `import {{ {vname} as .. }} from "{module}"`

## PatternUnbound

each side of `|` binds the same names: this one does not bind `{name}`, or the first does not

[Example](../compiler/vyrn-cli/tests/check/row_pattern_unbound.vyrn)

## TupleRule

the parts of a tuple have no names for a rule to read: make `{name}` a record, `type {name} = {{ low: Int64, high: Int64 }} where low <= high`

[Example](../compiler/vyrn-cli/tests/check/a_tuple_has_no_rule_and_no_wire_form.vyrn)

## PatternNameTwice

the pattern binds `{name}` twice, and a name holds one value

[Example](../compiler/vyrn-cli/tests/check/a_tuple_pattern_names_each_part.vyrn)

## BinderIsVariant

`{name}` is a variant of {ty}, and a lone name here binds the payload: write `{name}()` for the variant, or rename the binder

[Example](../compiler/vyrn-cli/tests/check/row_binder_is_variant.vyrn)

## AlternativeTypes

`{name}` is {a} in one alternative and {b} in another, and the arm has one body: write an arm for each

[Example](../compiler/vyrn-cli/tests/check/row_alternative_types.vyrn)

## PatternEmptyRange

this range holds no value: it ends before it starts

[Example](../compiler/vyrn-cli/tests/check/a_range_no_value_reaches_is_refused.vyrn)

## PatternUnreached

this pattern never runs: the patterns above it take every value it matches, and `_` or a name does not stand for the variants a `match` leaves out

[Example](../compiler/vyrn-cli/tests/check/row_pattern_unreached.vyrn)

## PatternCases

these patterns stand for {count} cases, and the limit is {limit}: write an arm for each variant and tell its payloads apart in a function of their own

[Example](../compiler/vyrn-cli/tests/check/row_pattern_cases.vyrn)

## PatternOneValue

`{field}` is {l} in every `{name}`, so a pattern does not read it: leave it out

[Example](../compiler/vyrn-cli/tests/check/a_pattern_names_the_fields_a_record_has.vyrn)

## PatternNoFields

`{name}`'s fields have no names here: write its patterns in order, `{name}(x)`

[Example](../compiler/vyrn-cli/tests/check/a_pattern_names_the_fields_a_record_has.vyrn)

## PatternFieldTwice

the pattern names the field `{field}` twice

[Example](../compiler/vyrn-cli/tests/check/a_pattern_names_the_fields_a_record_has.vyrn)

## PatternArity

variant `{vname}` has {want} payload(s), but the pattern binds {got}

[Example](../compiler/vyrn-cli/tests/check/rejects_payload_variant_without_binding.vyrn)

## TupleArity

{ty} has {want} parts, and the pattern names {got}

[Example](../compiler/vyrn-cli/tests/check/a_tuple_pattern_names_each_part.vyrn)

## NotTuple

a pattern `(a, b)` takes a tuple apart, and this value is {ty}

[Example](../compiler/vyrn-cli/tests/check/a_tuple_pattern_names_each_part.vyrn)

## IfNeedsElse

`if` used as an expression needs an `else` (every branch must yield a value)

[Example](../compiler/vyrn-cli/tests/check/if_expression_needs_an_else.vyrn)

## OtherCase

write `{union}` as the type, which holds both {a} and {b}

[Example](../compiler/vyrn-cli/tests/check/a_case_is_not_read_as_another_of_its_union.vyrn)

## AnyOfParam

take `any {p}` here in place of `{t}`: only each call knows the type `{t}` stands for

[Example](../compiler/vyrn-cli/tests/check/a_value_enters_an_any_protocol_by_its_impl.vyrn)

## AnyByImpl

write `impl {p} for {ty}`: a type enters `any {p}` by its impl of `{p}`

[Example](../compiler/vyrn-cli/tests/check/a_value_enters_an_any_protocol_by_its_impl.vyrn)

## AnyInside

build the {to} from its values: a value enters `any {p}` by itself, never inside another

[Example](../compiler/vyrn-cli/tests/check/a_value_enters_an_any_protocol_by_its_impl.vyrn)

## AnyStays

ask it through a member of `{p}`: an `any {p}` does not turn back into its type

[Example](../compiler/vyrn-cli/tests/check/a_value_enters_an_any_protocol_by_its_impl.vyrn)

## ArmMismatch

{form} have differing types: {rt} vs {bty}

[Example](../compiler/vyrn-cli/tests/check/if_expression_branches_must_unify.vyrn)

## ParamOperand

cannot combine type parameter `{t}` with {r}

## ParamTakes

`{sign}` on a `{t}` and {r} needs the bound `{t}: {bound}<{assoc} = {r}>`

[Example](../compiler/vyrn-cli/tests/check/a_bounds_fixed_types_type_the_operator.vyrn)

## ParamNeedsBound

`{sign}` on a `{t}` needs the bound `{t}: {bound}`

[Example](../compiler/vyrn-cli/tests/check/rejects_operation_on_unbounded_type_param.vyrn)

## ParamLogic

`&&`/`||` need Bool operands

## ParamMatch

`=~` needs a String operand, not `{t}`

## SimdIntDivide

`{ty}` has no `/`: no hardware has SIMD integer divide, so there is no instruction to emit. Read the lanes out and divide them, or use float lanes

[Example](../compiler/vyrn-cli/tests/check/a_vector_fills_its_bytes_with_numbers.vyrn)

## ConcatOperands

`+` concatenates two Strings, found {l} and {r}

[Example](../compiler/vyrn-cli/tests/check/state_block_lambda_is_checked.vyrn)

## ArithOperands

arithmetic needs matching numeric operands, found {l} and {r}

[Example](../compiler/vyrn-cli/tests/check/a_vector_does_not_mix_with_a_scalar_2.vyrn)

## ArithMissing

arithmetic needs matching numeric operands, found {l} and {r}

- Fix: give a value to use in place of `None`: `(a ?? 0) + b`, or `m.getOrInsert(k, 0) += b` for an entry of a map

[Example](../compiler/vyrn-cli/tests/check/arithmetic_on_an_entry_that_may_be_missing_names_the_default.vyrn)

## RangeEnds

`a..b` counts between two integers of one type, found {l} and {r}

[Example](../compiler/vyrn-cli/tests/check/row_range_ends.vyrn)

## FloatRemainder

no `%` on {f}; integer remainder only

[Example](../compiler/vyrn-cli/tests/check/remainder_on_floats_gets_the_integer_only_hint.vyrn)

## RemainderOperands

`%` needs matching integer operands, found {l} and {r}

## CompareOperands

comparison needs matching numeric or String operands, or a type with `impl Ord`, found {l} and {r}

[Example](../compiler/vyrn-cli/tests/check/string_ordering_type_rule_5.vyrn)

## EqualityOperands

`==`/`!=` needs matching scalar operands, or a type with `impl Eq`, found {l} and {r}

[Example](../compiler/vyrn-cli/tests/check/fn_types_still_rejected_where_illegal_3.vyrn)

## EqualityPart

`{op}` compares two values of {ty} by what they hold, and {part} inside them has no `Eq`

[Example](../compiler/vyrn-cli/tests/check/an_implied_impl_needs_every_field_and_reads_it.vyrn)

## NeverEqual

a `{name}` is never {cv} (predicate `where {pred}` is false), so this comparison is always `{verdict}`

[Example](../compiler/vyrn-cli/tests/check/a_comparison_that_never_holds_is_refused.vyrn)

## AnyCompared

`{op}` has no meaning for two values of {ty}: each may hold a value of another type, and `{p}` does not say how they compare

- Fix: compare what `{p}` declares, `{member}`
- Fix: write `impl {role} for {ty}`, whose member reads both values through `{p}`
- Fix: declare a union of the types, `type U = A | B`, with an `impl {role}`, where you know them all

[Example](../compiler/vyrn-cli/tests/check/two_values_of_an_any_protocol_have_no_equality.vyrn)

## LogicOperands

`&&`/`||` needs Bool operands, found {l} and {r}

## BitwiseMismatch

bitwise operators need matching integer operands, found {l} and {r}

## BitwiseOperands

bitwise operators need integer operands, found {l} and {r}

## MatchOperands

`=~` needs a String and a pattern, found {l} and {r}

## LaneType

{what} takes {lane} lanes, found {t}

[Example](../compiler/vyrn-cli/tests/check/a_vector_does_not_mix_with_a_scalar_1.vyrn)

## LaneCount

`{what}(..)` takes {lanes} lanes, got {got}

## LimitChoice

`{ty}` breaks the `where` of `{name}`: `{part}` is {is}, and it must be {want}

[Example](../compiler/vyrn-cli/tests/check/a_type_of_forty_levels_is_measured_once.vyrn)

## LimitBroken

`{ty}` breaks the `where` of `{name}`, `{clause}`: {read}

[Example](../compiler/vyrn-cli/tests/check/a_limit_counts_past_64_bits.vyrn)

## LimitUndecided

the compiler cannot decide the `where` of `{name}` for `{ty}`: `{clause}`

[Example](../compiler/vyrn-cli/tests/check/a_limit_counts_past_64_bits.vyrn)

## LimitWithin

in `{ty}`, {why}

[Example](../compiler/vyrn-cli/tests/check/a_call_that_breaks_a_limit_inside_a_type_is_refused.vyrn)

## LimitMixed

`{part}` names a parameter of the type and something else: a part of the `where` limits the parameters or states a rule of the fields, never both

[Example](../compiler/vyrn-cli/tests/check/a_limit_part_names_no_field.vyrn)

## LimitNotBool

`{part}` is no condition on the type's parameters: it compares numbers, the parameters that are numbers and `sizeOf<T>()`

[Example](../compiler/vyrn-cli/tests/check/a_limit_is_a_condition_on_the_parameters.vyrn)

## LimitAlias

`{name}` is another name for a type, so it has no `where` on its parameters: declare a record, or state it on the type that `{name}` names

[Example](../compiler/vyrn-cli/tests/check/a_limit_is_a_condition_on_the_parameters.vyrn)

## VectorLane

`{ty}` is no vector: `{lane}` is no number, and the lanes of a vector are numbers

[Example](../compiler/vyrn-cli/tests/check/a_lane_has_no_where.vyrn)

## LaneRule

`{ty}` is no vector: `{lane}` has a `where`, and a lane has none, so use the number type that `{lane}` is based on

[Example](../compiler/vyrn-cli/tests/check/a_lane_has_no_where.vyrn)

## VectorUnsized

nothing here gives the vector's type: write it, as in `Simd<Float32, 4>.{op}(..)`

## LaneArity

`lane` takes a vector and a lane index, got {got} argument(s)

## LaneReceiver

`lane` must be called on a vector or a mask (e.g. `v.lane(0)`), found {other}

## LaneIndex

a lane index must be in 0..={max}

[Example](../compiler/vyrn-cli/tests/check/a_constant_lane_is_below_the_count_2.vyrn)

## LaneIndexType

a lane index must be an Int64, found {t}

## ReplaceLaneArity

`replaceLane` takes a lane index and a value (it is `v.replaceLane(k, x)`), got {got} argument(s)

## ReplaceLaneReceiver

`replaceLane` must be called on a vector (e.g. `v.replaceLane(0, x)`), found {v}

## MaskArity

`{what}` takes no arguments (it is `m.{what}()`), got {got}

## MaskReceiver

`{what}` must be called on a mask (e.g. `(a < b).{what}()`), found {m}

## TotalArity

`total` takes no arguments (it is `v.total()`), got {got}

[Example](../compiler/vyrn-cli/tests/check/total_and_select_take_vectors_of_numbers.vyrn)

## TotalReceiver

`total` must be called on a vector of numbers (e.g. `v.total()`), found {v}

[Example](../compiler/vyrn-cli/tests/check/total_and_select_take_vectors_of_numbers.vyrn)

## SelectArity

`select` takes the two vectors it picks lanes from (it is `m.select(a, b)`), got {got} argument(s)

[Example](../compiler/vyrn-cli/tests/check/total_and_select_take_vectors_of_numbers.vyrn)

## SelectReceiver

`select` must be called on a mask (e.g. `(a < b).select(a, b)`), found {m}

[Example](../compiler/vyrn-cli/tests/check/total_and_select_take_vectors_of_numbers.vyrn)

## SelectOperand

`select` on {n} lanes takes two vectors of {n} numbers, found {t}

[Example](../compiler/vyrn-cli/tests/check/total_and_select_take_vectors_of_numbers.vyrn)

## VectorOpArity

`{what}.{op}(..)` takes {want} arguments, got {got}

## VectorStoreTarget

`{what}.store` needs an array binding as its first argument, not an expression

## VectorArrayType

`{what}.{op}` needs an Array<{lane}>, found {other}

## VectorIndexType

a vector load/store index must be an Int64, found {i}

## VectorStoreValue

`{what}.store` stores an {what}, found {v}

## VectorOpType

`{ty}.{what}` takes {ty}, found {t}

## VectorNoMethod

`{ty}` has no `{m}`

[Example](../compiler/vyrn-cli/tests/check/a_vector_fills_its_bytes_with_numbers.vyrn)

## FnValueArity

`{name}` is a function value taking {want} argument(s), got {got}

## FnValueArgType

`{name}` argument {arg} expects {pty}, found {aty}

[Example](../compiler/vyrn-cli/tests/check/call_readfile.vyrn)

## CallsLocal

`{name}` is a local of type {ty}, not a function

- Fix: rename the local to call the function `{name}`

[Example](../compiler/vyrn-cli/tests/check/a_local_hides_a_function_in_call_position.vyrn)

## TestOnly

`{name}` is only available inside a `test` block: in ordinary code, use a refinement type or return a `Result` to signal failure

[Example](../compiler/vyrn-cli/tests/check/assert_outside_a_test_is_rejected_1.vyrn)

## TakesTwo

`{name}` takes 2 arguments, got {got}

## AssertEqOperands

`assertEq` needs two equal, equatable values, found {a} and {b}

[Example](../compiler/vyrn-cli/tests/check/asserteq_needs_equal_equatable_types.vyrn)

## BlackBoxOutsideBench

`blackBox` is only available inside a `bench` or `test` block: it exists to defeat the optimizer while measuring, not for ordinary code

## TakesOne

`{name}` takes 1 argument, got {got}

## PanicArity

`panic` takes 1 String argument, got {got}

## PanicType

`panic` needs a String, found {t}

## GenOnly

`{name}` is only available during generation

[Example](../compiler/vyrn-cli/tests/check/syntax_parser_is_gen_only.vyrn)

## GenOnlyQuote

`vyrn"…"` code quotes are only available during generation

## QuoteSplice

cannot splice {t} into a code quote (expected String, number, Bool, Name or Code)

## GenArity

`{name}` takes {want} arguments, got {got}

## QuoteSpliceArray

cannot splice an `Array<Code>` into a code quote

- Fix: join the elements with `join(xs, sep)` from `std/generator/code`

[Example](../compiler/vyrn-cli/tests/refusals/r72_an_array_of_code_in_a_hole.vyrn)

## QuoteSpliceOption

cannot splice an `Option<Code>` into a code quote

- Fix: write `x ?? vyrn""` for nothing in its place

[Example](../compiler/vyrn-cli/tests/refusals/r73_an_option_of_code_in_a_hole.vyrn)

## QuoteGlued

a hole glued to a word writes part of a name, so it takes a `Name`, found {t}

- Fix: make the `Name` with `name(s)`, which checks the identifier

[Example](../compiler/vyrn-cli/tests/refusals/r71_a_glued_hole_takes_a_name.vyrn)

## RenderType

`render` needs a Code value, found {t}

## BytesArity

`bytes` takes 1 argument, or 3 with a byte range, got {got}

## BytesType

`bytes` needs a String, found {t}

## UnaryOperand

`{what}` needs {admits}, found {t}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## BytesOffsets

`bytes` needs Int64 offsets, found {n}

## PushReceiver

`push` needs an Array as its first argument, found {other}

## PushMissing

`push` needs an Array, and `{place}[..]` is {other}, because the key may be missing

- Fix: `{place}.getOrInsert(.., []).push(..)` adds the key with an empty array if it is missing

[Example](../compiler/vyrn-cli/tests/check/a_push_into_an_entry_that_may_be_missing_names_the_default.vyrn)

## ArrayOpValue

`{op}` value is {v} but the array holds {elem}

[Example](../compiler/vyrn-cli/tests/check/rejects_push_wrong_element_type.vyrn)

## MapKeyMismatch

the map is keyed by {key}, but the key here is {k}

[Example](../compiler/vyrn-cli/tests/check/a_map_takes_a_key_of_its_key_type.vyrn)

## IndexReceiver

indexing needs an Array or String, found {other}

## IndexType

`at` index must be an Int64, found {i}

## TakesNone

`{name}` takes no arguments

[Example](../compiler/vyrn-cli/tests/check/copy_takes_no_arguments.vyrn)

## SwapRemoveArity

`swapRemove` takes 1 argument (an index), got {got}

## ArrayOpIndex

`{op}` index must be an Int64, found {i}

## CopyOwned

this copies a value of `{owned}`, which has a release and no `impl Copy`, so both copies would release it

- Fix: copy the parts you need; a type's own module may declare what a copy means with `impl Copy`

[Example](../compiler/vyrn-cli/tests/check/copy_refuses_a_stream.vyrn)

## CopyLent

`{callee}` copies the function it is given, and this one captures a value of `{owned}`, which has a release and no `impl Copy`, so both copies would release it

- Fix: capture the parts you need; a type's own module may declare what a copy means with `impl Copy`

[Example](../compiler/vyrn-cli/tests/check/a_function_its_callee_copies_captures_no_released_value.vyrn)

## MapOpReceiver

`{op}` needs a Map as its receiver, found {other}

## MapOpArity

`{op}` takes 1 argument (a key)

## MapRemoveReceiver

`remove` needs a plain map variable as its receiver

## ConversionArity

`{name}` conversion takes 1 argument, got {got}

## ConversionType

`{name}(..)` converts a number, found {src}

[Example](../compiler/vyrn-cli/tests/check/a_call_of_an_alias_of_a_number_takes_a_number.vyrn)

## TargetAsTypeArg

`{name}` names its target as a type argument: write `{name}<{was}>({suffix})`

## SchemaOfUnion

`schemaOf` describes one declaration, and `{t}` is a union of several: ask it of each member

[Example](../compiler/vyrn-cli/tests/check/schema_of_a_union_is_refused.vyrn)

## SchemaOfCall

`{name}` cannot state the rule of `{t}`: it calls a function, and no schema keyword does

[Example](../compiler/vyrn-cli/tests/check/json_schema_cannot_state_a_rule_that_calls.vyrn)

## ContractOfArity

`contractOf` takes 1 argument (a contract name), got {got}

## ContractOfUnknown

`contractOf` needs a declared contract name; `{cn}` is not a contract

[Example](../compiler/vyrn-cli/tests/check/contract_of_rejects_a_name_that_is_not_a_contract.vyrn)

## ContractOfName

`contractOf` needs a contract name

## NoRuleToCheck

`{name}` has no rule of `{t}` to check: neither it nor a part of it states a `where`, or the part is in a union of records or a type that holds itself, whose values are checked where they are made

[Example](../compiler/vyrn-cli/tests/check/a_type_with_no_rule_has_nothing_to_validate.vyrn)

## UnruledArg

`{name}` takes a value of `{raw}`, got {got}

[Example](../compiler/vyrn-cli/tests/check/a_value_to_validate_has_the_fields_of_the_type.vyrn)

## ToJsonArity

`toJson` takes 1 argument (a value), got {got}

## ToJsonUncodable

`toJson` cannot encode `{off}` (not a codable type)

[Example](../compiler/vyrn-cli/tests/check/validation_stays_non_codable.vyrn)

## ListType

`@list` needs an Array, found {other}

## SomePayload

`Some` payload is {aty} but Option<{want}> was expected

## InferVariant

cannot infer the type of `{name}(..)`; add an annotation (e.g. `-> Result<Int64, Int64>`)

[Example](../compiler/vyrn-cli/tests/check/rejects_uninferable_ok.vyrn)

## VariantPayload

`{name}` payload is {aty} but {want_ty} was expected

## InferParam

cannot infer type parameter `{tp}` of `{name}`

[Example](../compiler/vyrn-cli/tests/check/a_function_of_an_applied_type_takes_every_argument.vyrn)

## NeedsReceiver

`{name}` needs a `self` receiver

## AmbiguousBound

`{name}` is ambiguous: protocols {protocols} all declare it for this receiver; call `{recv}::{first}.{name}(..)` to pick one

[Example](../compiler/vyrn-cli/tests/refusals/r83_two_bounds_declare_one_method.vyrn)

## AmbiguousImpl

`{name}` is ambiguous: protocols {protocols} all implement it for this receiver; call `{recv}::{first}.{name}(..)` to pick one

[Example](../compiler/vyrn-cli/tests/refusals/r82_two_impls_declare_one_method.vyrn)

## ProtocolCallUnknown

`{protocol}` is not a protocol, so `{recv}::{protocol}.{name}(..)` calls nothing

[Example](../compiler/vyrn-cli/tests/refusals/r79_a_protocol_call_names_no_protocol.vyrn)

## ProtocolLacksMethod

protocol `{protocol}` declares no method `{name}`

[Example](../compiler/vyrn-cli/tests/refusals/r80_a_protocol_call_names_a_method_the_protocol_lacks.vyrn)

## BoundAssociatedType

`{name}` mentions `{proto}`'s associated type `{a}`, which the bound `{t}: {proto}` leaves open: fix it, as in `{t}: {proto}<{a} = Int64>`

[Example](../compiler/vyrn-cli/tests/check/an_associated_type_resolves_at_the_impl_and_not_through_a_bound_2.vyrn)

## BoundFixesUnknown

the bound `{tp}: {proto}` fixes `{assoc}`, but `{proto}` declares no such associated type

[Example](../compiler/vyrn-cli/tests/check/a_bound_fixes_what_its_protocol_declares.vyrn)

## BoundFixesTwice

the bound `{tp}: {proto}` fixes `{assoc}` twice

[Example](../compiler/vyrn-cli/tests/check/a_bound_fixes_what_its_protocol_declares.vyrn)

## CtorBoundFixes

`{tp}` is a constructor parameter, so its bound `{proto}` cannot fix `{assoc}`

[Example](../compiler/vyrn-cli/tests/check/a_bound_fixes_what_its_protocol_declares.vyrn)

## NotImplemented

{recv} does not implement protocol `{proto}` (needed for `.{name}(..)`)

[Example](../compiler/vyrn-cli/tests/check/a_derived_member_needs_each_fields_impl.vyrn)

## NoImplTakes

no `impl {proto} for {recv}` takes {operand} (needed for `.{name}(..)`)

[Example](../compiler/vyrn-cli/tests/check/an_operator_names_the_operand_no_impl_takes.vyrn)

## LiteralAmbiguous

an `impl {proto} for {recv}` by {first} and one by {second} both take this literal (needed for `.{name}(..)`): bind it to a name of the type you mean, `let n: {first} = ..`

[Example](../compiler/vyrn-cli/tests/check/a_literal_operand_two_impls_take_is_refused.vyrn)

## ProjectionOnBound

`{name}` is a projection, and a projection inlines at its access site: a `<T: ..>` receiver has no body to inline, so call `.{name}(..)` on a concrete type

[Example](../compiler/vyrn-cli/tests/check/a_bounded_receiver_cannot_dispatch_a_projection.vyrn)

## UnknownFunction

call to unknown function `{name}`

[Example](../compiler/vyrn-cli/tests/check/a_removed_spelling_is_an_unknown_name_1.vyrn)

## BoundUnsatisfied

`{shown}` requires `{tp}: {b}`, but {concrete} does not satisfy `{b}`

[Example](../compiler/vyrn-cli/tests/check/a_default_type_meets_the_bound.vyrn)

## ArgNotFn

`{callee}` argument {arg} expects a function; `{vn}` is neither a lambda nor a known function

## LambdaTuple

this lambda takes {got} parameters, and it is passed one tuple, {ty}: write `(({names})) -> ..` to name the parts

[Example](../compiler/vyrn-cli/tests/check/a_lambda_names_a_tuples_parts_in_its_own_parentheses.vyrn)

## LambdaArity

this lambda takes {got} parameter(s), but the expected function type `{exp}` takes {want}

## FnValueUnsolved

`{name}` cannot be stored as `{exp}`: nothing has solved {params} here, so there is no signature to check `{name}` against. Annotate the binding with a type that names `{first}`

[Example](../compiler/vyrn-cli/tests/check/a_fn_field_declared_before_its_solver_is_refused_in_either_order_2.vyrn)

## GenericFnValue

`{name}` is generic and has a parameter that is a function, is not `read` or has a `where` clause, so it cannot be used as a function value

[Example](../compiler/vyrn-cli/tests/check/a_generic_function_that_keeps_its_argument_is_no_function_value.vyrn)

## ExternFnValue

an `extern` function cannot be used as a function value: the host boundary dispatches by name

[Example](../compiler/vyrn-cli/tests/check/an_extern_function_is_not_a_function_value.vyrn)

## GenFnCall

`{name}` is a `gen fn`, so only a `gen fn`, a test, a bench or the `from` of an import may call it; make the caller a `gen fn`

[Example](../compiler/vyrn-cli/tests/refusals/r84_main_calls_a_gen_fn.vyrn)

## GenFnValue

a `gen fn` runs at generation time and cannot be used as a function value

[Example](../compiler/vyrn-cli/tests/check/a_gen_fn_is_not_a_function_value.vyrn)

## FnValueCapability

`{name}` cannot be used as a function value: it takes `{param}` by `{cap}`, and a `fn` type reads every argument

[Example](../compiler/vyrn-cli/tests/check/rejects_a_consume_function_passed_as_a_fn_argument.vyrn)

## FnValueClause

`{name}` cannot be used as a function value: its parameter `{param}` has a `where` clause, and a call through a `fn` value checks none

[Example](../compiler/vyrn-cli/tests/refusals/r56_a_function_value_with_a_clause.vyrn)

## ClauseForm

the `where` clause of parameter `{param}` may compare only `value`, an earlier `read` parameter, the `.length`, `.byteLength` or integer field of one, the `.length` of a field of one, and integer literals, of one integer type, or sums and literal multiples of them over `Int64`, joined by `&&`

[Example](../compiler/vyrn-cli/tests/check/a_clause_names_a_fields_length_but_no_deeper_part.vyrn)

## ClauseProduct

a `where` clause multiplies `{a}` by `{b}`, and only a conjunct of a result clause or a loop invariant of a function with a `proof` block multiplies two values

[Example](../compiler/vyrn-cli/tests/refusals/r55_a_clause_multiplies_two_values.vyrn)

## ClauseOwn

the `where` clause of parameter `{param}` names `{param}`: a clause writes the value it constrains as `value`

[Example](../compiler/vyrn-cli/tests/refusals/r372_a_clause_names_its_own_parameter.vyrn)

## ClauseLater

the `where` clause of parameter `{param}` names `{name}`, which is no parameter declared before it

[Example](../compiler/vyrn-cli/tests/refusals/r53_a_clause_names_a_later_parameter.vyrn)

## ClauseChanges

the `where` clause of parameter `{param}` reads `{name}`, a `{cap}` parameter the body may change

[Example](../compiler/vyrn-cli/tests/refusals/r54_a_clause_names_a_consume_parameter.vyrn)

## ClausesClash

no call of `{name}` passes its `where` clauses: {why}

[Example](../compiler/vyrn-cli/tests/check/clauses_that_contradict_each_other_are_warned_of.vyrn)

## ResultClash

no return of `{name}` passes its result clause: {why}

[Example](../compiler/vyrn-cli/tests/check/clauses_that_contradict_each_other_are_warned_of.vyrn)

## TypeClash

no value passes the `where` clause of `{name}`: {why}

[Example](../compiler/vyrn-cli/tests/check/clauses_that_contradict_each_other_are_warned_of.vyrn)

## ClauseEntry

`{name}` may not carry a `where` clause on a parameter: {why}

[Example](../compiler/vyrn-cli/tests/refusals/r58_a_clause_on_an_export_extern_fn.vyrn)

## OrderField

`{order}` names `{field}`, which is no field of `{elem}`

[Example](../compiler/vyrn-cli/tests/check/an_order_names_a_field_of_its_type.vyrn)

## OrderKey

`{order}` orders by `{field}`, of type `{ty}`: an order's key is an integer, a `Bool` or a `String`

[Example](../compiler/vyrn-cli/tests/check/an_order_key_is_a_scalar.vyrn)

## OrderElem

`{order}` orders `{elem}` by its own value, and only an integer, a `Bool` or a `String` has one: name the fields to order by

[Example](../compiler/vyrn-cli/tests/check/an_order_of_a_record_names_its_fields.vyrn)

## OrderThen

`Then` joins two orders of one type: `{a}` and `{b}` order different types

[Example](../compiler/vyrn-cli/tests/check/then_joins_orders_of_one_type.vyrn)

## OrderArity

`{name}` takes {want}

[Example](../compiler/vyrn-cli/tests/check/desc_takes_one_order.vyrn)

## OrderInstance

`{call}` orders by `{order}`, and these type arguments join orders of different types

[Example](../compiler/vyrn-cli/tests/refusals/r370_an_instance_that_joins_orders_of_two_types.vyrn)

## OrderUnwritten

`{call}` orders here by `{order}`, which `{caller}` does not write, so no call of `{caller}` answers that it joins orders of one type: write `{order}` in `{caller}`

[Example](../compiler/vyrn-cli/tests/refusals/r371_a_generic_order_its_caller_does_not_write.vyrn)

## NotAnOrder

`{ty}` is no order: an order is an `Asc`, a `Desc` or a `Then`

[Example](../compiler/vyrn-cli/tests/check/desc_reverses_only_an_order.vyrn)

## FactConjunct

`{word}` states a fact, which no run-time check decides, so it is joined to its clause only by `&&`, never under `||` or `!`

[Example](../compiler/vyrn-cli/tests/check/a_fact_is_only_a_conjunct.vyrn)

## OpaqueConjunct

`{clause}` is no comparison of integers, so no case of a `||` decides it: join it to its clause by `&&`

[Example](../compiler/vyrn-cli/tests/check/an_opaque_predicate_is_a_conjunct.vyrn)

## OpaquePredicate

a `where` clause calls `{name}`, {why}: a clause calls only a function that takes `read` parameters and answers `Bool`

[Example](../compiler/vyrn-cli/tests/check/a_clause_calls_only_a_bool_function.vyrn)

## ImpliesForm

`{clause}` states an implication, which only a result clause states, as a conjunct, between conjunctions of predicate calls and comparisons

[Example](../compiler/vyrn-cli/tests/check/an_implication_joins_opaque_atoms.vyrn)

## WindowForm

`{clause}` compares two arrays element for element, which a clause writes `all(k in 0..n, xs[from + k] == ys[k])`: `xs` and `ys` arrays or `old(..)` of one, an offset `from` on one side at most, `k != i ==>` before the comparison to leave slot `i` out, and integer sums that do not read `k` for `n`, `from` and `i`

[Example](../compiler/vyrn-cli/tests/check/an_element_comparison_of_two_offsets_is_refused.vyrn)

## ImpliesOutside

`==>` states an implication, which only a `where` clause on a result reads

[Example](../compiler/vyrn-cli/tests/check/an_implication_is_no_expression.vyrn)

## OpaqueImpure

a `where` clause calls `{name}`, whose effects are `{effects}`: a clause calls only a function that does no more than allocate and trap

[Example](../compiler/vyrn-cli/tests/check/an_effectful_predicate_is_refused.vyrn)

## OpaqueUnshown

{need} needs `{clause}`, and nothing shows it holds here

[Example](../compiler/vyrn-cli/tests/check/a_let_element_promise_needs_a_store.vyrn)

## OpaqueUnmet

{need} needs `{clause}`, and nothing shows it holds here: `{callee}` on line {at} states its clause only where `{ty}: {b}`, and no impl gives `{ty}` that

[Example](../compiler/vyrn-cli/tests/check/a_key_with_an_unproved_eq_gets_no_map_fact.vyrn)

## OpaqueBroken

this {write} drops `{clause}`, which {need} on line {line} needs

[Example](../compiler/vyrn-cli/tests/check/a_result_element_fact_needs_its_store.vyrn)

## FactOrder

`{word}<{ty}>(value)` names `{ty}`, which is no order: write an `Asc`, a `Desc`, a `Then`, or a type parameter bound by `Order`

[Example](../compiler/vyrn-cli/tests/check/a_fact_clause_names_an_order.vyrn)

## FactSubject

`{word}<{order}>(value)` states a fact of an `Array<{elem}>`, and `value` is of type `{ty}`

[Example](../compiler/vyrn-cli/tests/check/a_fact_clause_orders_the_elements_of_its_array.vyrn)

## FactMissing

`{callee}` needs `{word}<{order}>` of {arg}, and nothing shows it holds

[Example](../compiler/vyrn-cli/tests/check/an_unsorted_array_cannot_be_searched.vyrn)

## FactOtherOrder

`{callee}` needs `{word}<{order}>` of {arg}, and it holds `{word}<{held}>`

[Example](../compiler/vyrn-cli/tests/check/an_array_sorted_by_another_order_cannot_be_searched.vyrn)

## FactBroken

`{callee}` needs `{word}<{order}>` of {arg}, and the {write} on line {at} may break it

[Example](../compiler/vyrn-cli/tests/check/main_page_ages.vyrn)

## ResultFactMissing

the result of `{name}` holds `{word}<{order}>`, and nothing shows the value returned here does

[Example](../compiler/vyrn-cli/tests/check/a_result_fact_the_body_does_not_establish_is_refused.vyrn)

## FrameUnkept

the result clause of `{name}` keeps every key of `{state}`, and a write of `{state}` before this return may add or drop one: only a write whose callee keeps every key, or one at a key `{state}` holds, keeps them

[Example](../compiler/vyrn-cli/tests/refusals/r336_a_body_that_may_add_a_key_keeps_no_frame.vyrn)

## CarryUnshown

the result clause of `{name}` states `{says}` for every `j`, and this return does not show it: a call whose clause states it, or a `for` over every key that ends each turn with it, does

[Example](../compiler/vyrn-cli/tests/check/a_result_without_a_key_of_its_argument_is_refused.vyrn)

## FactUnproved

the logic kernel accepts no proof of a fact the judgment derives here: {why}

## ResultFactBroken

the result of `{name}` holds `{word}<{order}>`, and the {write} on line {at} may break it

## LetClauseForm

the `where` clause of `{name}` may compare only `value`, its `.length`, `.byteLength` or integer field, the `.length` of its field, and integer literals, of one integer type, or sums and literal multiples of them over `Int64`, and state facts of `value`, joined by `&&`

[Example](../compiler/vyrn-cli/tests/check/a_let_clause_sums_only_int64.vyrn)

## LetClauseName

the `where` clause of `{binding}` names `{name}`, which is no local name in scope: a `let` clause states a rule of `value` and the names before it

[Example](../compiler/vyrn-cli/tests/check/a_let_clause_names_only_local_names.vyrn)

## PromiseMissing

`{name}` promises `{word}<{order}>(value)`, and nothing shows the value it is given here holds it

[Example](../compiler/vyrn-cli/tests/check/a_let_promise_holds_of_the_value_it_binds.vyrn)

## PromiseBroken

the {write} on line {at} may break the promise of `{name}` on line {line}, `{word}<{order}>(value)`

- Fix: drop the promise first: `let mut ys: {ty} = {name}`

[Example](../compiler/vyrn-cli/tests/check/a_store_and_a_modify_call_may_break_a_promise.vyrn)

## ClauseBroken

the {write} on line {at} may break the clause of parameter `{name}` on line {line}, `{word}<{order}>(value)`, which holds after every write of a `modify` parameter

[Example](../compiler/vyrn-cli/tests/check/a_push_may_break_a_modify_parameter_fact.vyrn)

## ResultClauseForm

the `where` clause on the result of `{name}` may compare only `value`, a `read` or `modify` parameter, the `.length`, `.byteLength` or integer field of one, the `.length` of a field of one, `old(e)` of a parameter or a part of one, and integer literals, of one integer type, or sums and literal multiples of them over `Int64`, joined by `&&` and `||` and negated by `!`

[Example](../compiler/vyrn-cli/tests/refusals/r68_a_result_clause_sums_only_int64.vyrn)

## OldOutside

`old(e)` is the value of `e` where a call starts, so only a result clause names it, and a loop's rule where a call takes `old(xs)` of a `modify` parameter

[Example](../compiler/vyrn-cli/tests/refusals/r114_old_outside_a_result_clause.vyrn)

## MeasureForm

the loop on line {line} counts down something other than a number: `decreases m` takes an `Int64` sum of its names and integer literals

[Example](../compiler/vyrn-cli/tests/check/a_measure_of_a_string_is_refused.vyrn)

## MeasureInside

`decreases(m)` inside a `where` is now a clause of its own, after the rules: `while k > 0 where k >= 0 decreases k`

[Example](../compiler/vyrn-cli/tests/check/a_measure_inside_a_where_says_the_clause_it_is_now.vyrn)

## MeasureStart

the measure of the loop on line {line}, `{m}`, may be negative where the loop turns: {why}

[Example](../compiler/vyrn-cli/tests/check/a_loop_measure_that_may_be_negative_is_refused.vyrn)

## MeasureFall

the measure of the loop on line {line}, `{m}`, may not fall on a turn that ends on line {at}: {why}

[Example](../compiler/vyrn-cli/tests/check/a_loop_measure_that_may_not_fall_is_refused.vyrn)

## InvariantForm

the invariant of the loop on line {line} may compare only names in scope, their `.length`, `.byteLength` or integer field, the `.length` of a field of one, and integer literals, of one integer type, or sums and literal multiples of them over `Int64`, joined by `&&`

[Example](../compiler/vyrn-cli/tests/check/an_invariant_compares_names_joined_by_and.vyrn)

## InvariantName

the invariant of the loop on line {line} names `{name}`, which is no local in scope

[Example](../compiler/vyrn-cli/tests/check/an_invariant_names_only_locals_in_scope.vyrn)

## InvariantBinds

the invariant of the loop on line {line} names `{name}`, which the loop binds

[Example](../compiler/vyrn-cli/tests/check/an_invariant_names_no_binding_of_the_loop.vyrn)

## ValueWriteBreaks

`{write}` may break the promise of `{binding}` on line {line}, which is read later; prove it or end `{binding}` first: {why}

[Example](../compiler/vyrn-cli/tests/check/a_move_renames_the_name_a_value_type_reads.vyrn)

## InvariantEntry

the invariant of the loop on line {line}, `{inv}`, does not hold where the loop starts: {why}

[Example](../compiler/vyrn-cli/tests/check/a_loop_rule_that_fails_is_named.vyrn)

## InvariantTurn

the invariant of the loop on line {line}, `{inv}`, may not hold after a turn that ends on line {at}: {why}

[Example](../compiler/vyrn-cli/tests/check/an_invariant_a_turn_may_break_is_refused.vyrn)

## ResultClauseName

the `where` clause on the result of `{name}` names `{param}`, which is no parameter of `{name}`

[Example](../compiler/vyrn-cli/tests/refusals/r69_a_result_clause_names_no_parameter.vyrn)

## ResultClauseChanges

the `where` clause on the result of `{name}` reads `{param}`, a `{cap}` parameter the body may change

[Example](../compiler/vyrn-cli/tests/refusals/r70_a_result_clause_names_a_consume_parameter.vyrn)

## AwaitMissing

`{callee}` waits, and its call has no `await` or `fork`

- Fix: write `await` to wait for it here, or `fork` to run it in a task of its own

[Example](../compiler/vyrn-cli/tests/check/a_waiting_call_without_await_is_refused.vyrn)

## ReleaseWaits

`{callee}` waits, and the end of the value calls it, where no `await` can stand

- Fix: do what waits in a function that takes the value with `consume`, `await` that call where the value ends, and keep in `release` only what does not wait

[Example](../compiler/vyrn-cli/tests/check/a_release_that_waits_is_refused.vyrn)

## CopyWaits

`{callee}` waits, and the copy of a value that holds one calls it, where no `await` can stand

- Fix: write `await part.copy()` for that part and build the value from the copies

[Example](../compiler/vyrn-cli/tests/check/a_copied_part_that_waits_is_refused.vyrn)

## AwaitMissingValue

`{callee}` waits, and its call has no `await`

- Fix: write `await` before the call

[Example](../compiler/vyrn-cli/tests/check/a_waiting_function_value_called_without_await_is_refused.vyrn)

## AwaitNoWait

`await` marks a call that waits, and `{callee}` does not wait

[Example](../compiler/vyrn-cli/tests/check/an_await_on_an_element_read_is_refused.vyrn)

## ForkValue

`fork` starts a call of a declared function or a method, and `{name}` is a function value

- Fix: fork a function that calls `{name}`

[Example](../compiler/vyrn-cli/tests/refusals/r105_a_fork_through_a_function_value.vyrn)

## ForkTakesValue

`fork` cannot start `{callee}` over a function value: the task may outlive what the value captures

- Fix: fork a function that takes no function value, or `await` the call here

[Example](../compiler/vyrn-cli/tests/refusals/r108_a_fork_over_a_function_value.vyrn)

## ForkInRegion

`fork` cannot start a task inside a `region`: the task may outlive the region's arena

[Example](../compiler/vyrn-cli/tests/refusals/r106_a_fork_inside_a_region.vyrn)

## RegionAllocator

`region in` takes a local variable declared with `let mut`, or a `modify` parameter

- Fix: store the allocator in a `let mut` before the region

[Example](../compiler/vyrn-cli/tests/refusals/r391_a_region_in_an_allocator_that_is_no_local.vyrn)

## RegionAllocatorScalar

`{name}` is the allocator of a `region`, and its type `{ty}` is no record or union

- Fix: keep the value in a field of a record that implements `Places`

[Example](../compiler/vyrn-cli/tests/refusals/r394_an_allocator_that_is_a_number.vyrn)

## RegionUsesAllocator

`{name}` is the allocator of the enclosing `region`, so nothing in the region may use it

[Example](../compiler/vyrn-cli/tests/refusals/r392_a_region_that_uses_its_allocator.vyrn)

## AwaitInRegion

`await` may not stand inside a `region in`: another task would allocate from this region's allocator

- Fix: wait before the region, or after it

[Example](../compiler/vyrn-cli/tests/refusals/r393_an_await_in_a_region_with_an_allocator.vyrn)

## ForkScopedResult

`fork` cannot start a call that answers `{ty}`, which holds a `Scoped` value

- Fix: discharge the scoped value inside the call, and return what it gave

[Example](../compiler/vyrn-cli/tests/check/a_fork_of_a_call_that_answers_a_stream_is_refused.vyrn)

## ForkNoWait

`fork` starts a call that waits, and `{callee}` does not wait

[Example](../compiler/vyrn-cli/tests/refusals/r101_a_fork_of_a_call_that_does_not_wait.vyrn)

## ForkModify

`fork` hands its task every argument, and argument {arg} of `{callee}` is `modify`: the task may outlive `{place}`

- Fix: return the value from `{callee}` instead

[Example](../compiler/vyrn-cli/tests/refusals/r102_a_fork_with_a_modify_argument.vyrn)

## AwaitInside

`{callee}` waits only because it calls `{param}` with no `await`

- Fix: pass a function that does not wait

[Example](../compiler/vyrn-cli/tests/check/a_waiting_value_a_std_function_calls_is_refused_at_the_call.vyrn)

## EffectsBeyond

`{callee}` takes a `{param}` whose effects are at most {most}, and the function given here also has {over}{why}

- Fix: do that work before or after the call, or give a parameter passed on here an `effects` clause of its own

[Example](../compiler/vyrn-cli/tests/check/a_job_that_sends_on_a_channel_is_refused.vyrn)

## ClaimEffects

`{name}` breaks its `where` clause: `{callee}` takes a function whose effects are at most {most}, and `{name}` also has {over}{why}

- Fix: move that work out of `{name}`, or remove that part of its clause

[Example](../compiler/vyrn-cli/tests/check/a_promise_of_a_gpu_refuses_an_effect.vyrn)

## ClaimOfValue

`{value}` stands in a part of the `where` clause of `{name}` that is about `{name}` itself: the compiler settles that part, and no call gives it a value

- Fix: join the two parts with `&&`

[Example](../compiler/vyrn-cli/tests/check/a_promise_about_a_function_names_no_value.vyrn)

## ClaimGeneric

`{name}` is generic, so its `where` clause cannot be about `{name}` itself: the compiler settles such a part once, and each type of a call makes another function

- Fix: promise it of a function that calls `{name}` with its types

[Example](../compiler/vyrn-cli/tests/check/a_generic_function_promises_nothing_of_itself.vyrn)

## ClaimOutside

`{callee}` asks about a function while the program compiles, and only the `where` clause of that function can ask

- Fix: write it after the result type of the function, as in `where {callee}(..)`

## LaneApart

two turns of this loop may meet at one element: a turn has {window} to itself, and this index may be outside it: {why}

- Fix: index by the loop's variable, read from an array the loop does not write, or only add to its elements

[Example](../compiler/vyrn-cli/tests/refusals/r395_two_turns_may_meet_at_one_element.vyrn)

## LaneStore

a turn of this loop writes `{name}`, which every other turn shares: a turn may write only its own elements of an array from outside the loop, or an integer that the turns only add to, or only join by one of `&`, `|` and `^`, and do not read

[Example](../compiler/vyrn-cli/tests/refusals/r396_a_turn_writes_a_shared_name.vyrn)

## LaneClaimed

a turn of this loop replaces an element of `{name}` that owns memory, and another turn may replace the same one

- Fix: store numbers or records of numbers, and make the rest from them after the loop

[Example](../compiler/vyrn-cli/tests/check/a_turn_replaces_no_claimed_string.vyrn)

## LaneWhole

a turn of this loop reads `{name}` whole, and other turns write its elements

- Fix: read its elements by the loop's variable, or copy the array before the loop

[Example](../compiler/vyrn-cli/tests/refusals/r397_a_turn_reads_a_written_array_whole.vyrn)

## LaneElement

a turn of this loop reads `{name}`, a name from before the loop for `{array}` or a part of it, and other turns write elements of `{array}`

- Fix: copy what the turns read before the loop, or read it in the turn by the loop's variable

[Example](../compiler/vyrn-cli/tests/refusals/r405_an_element_named_before_turns_that_write_it.vyrn)

## LaneLeaves

`{what}` may not leave a loop whose turns run at once: the other turns run to their end

[Example](../compiler/vyrn-cli/tests/refusals/r398_a_break_out_of_turns_at_once.vyrn)

## LaneEffects

the turns of this `parallel` loop run at once, so their effects are at most {most}, and a turn also has {over}{why}

- Fix: do that work before or after the loop

[Example](../compiler/vyrn-cli/tests/refusals/r399_a_turn_that_prints.vyrn)

## LaneOutside

{name} reads or writes what a device holds, and only a kernel may{why}

- Fix: do it in a function or loop the device runs, or read with a call that waits, such as `await a.get(i)`

[Example](../compiler/vyrn-cli/tests/refusals/r417_a_kept_array_read_outside_a_kernel.vyrn)

## ElseLeaves

`{what}` may not leave a region with an `else`: what the region changed is kept only where it ends

- Fix: set a variable in the region, and leave after it

[Example](../compiler/vyrn-cli/tests/refusals/r408_a_way_out_of_a_region_with_an_else.vyrn)

## ElseChanges

a region with an `else` may not change `{name}` in place, or read it after assigning it, because the `else` finds it as it was before the region

- Fix: change a copy in the region, and assign it: `let mut changed = {name}.copy()`, and at the end `{name} = changed`

[Example](../compiler/vyrn-cli/tests/refusals/r410_a_hidden_copy_in_a_region_with_an_else.vyrn)

## ElseTakes

a region with an `else` may not take `{name}` from outside it, because the `else` finds it as it was before the region

- Fix: take `{name}.copy()`, or move `{name}` after the region

[Example](../compiler/vyrn-cli/tests/refusals/r414_an_outside_payload_taken_in_a_region_with_an_else.vyrn)

## ElseEffects

a `region` with an `else` may only do what the `else` can undo, and this one has {over}{why}

- Fix: do that work before or after the region

[Example](../compiler/vyrn-cli/tests/refusals/r409_an_effect_of_a_region_with_an_else.vyrn)

## EffectsOverClause

`{name}` states effects of at most {most}, and its body also has {over}{why}

- Fix: move that work out of `{name}`, or add the missing effects to its clause

[Example](../compiler/vyrn-cli/tests/check/main_page_noisy.vyrn)

## EffectsOverMember

`{protocol}.{member}` has effects of at most {most} in every impl, and `{name}` also has {over}{why}

- Fix: move that work out of `{name}`

[Example](../compiler/vyrn-cli/tests/refusals/r411_an_allocator_that_prints.vyrn)

## EffectsOfNoFn

the `effects` clause of parameter `{param}` of `{name}` bounds a function, and its type is no `fn` type

[Example](../compiler/vyrn-cli/tests/check/an_effects_clause_needs_a_function_type.vyrn)

## InitializerWaits

a module-state initializer cannot wait, and `{callee}` waits: state is set before `main` runs

[Example](../compiler/vyrn-cli/tests/check/a_module_state_initializer_cannot_wait.vyrn)

## MemberGivesValue

`{member}` gives a value, so a change of it would be lost: only a member with `-> modify T` gives a place to change

- Fix: give `{member}` a result `-> modify T`, or change a copy and store it

[Example](../compiler/vyrn-cli/tests/check/only_a_member_that_gives_a_place_may_be_changed_through.vyrn)

## MemberOfGivenPlace

`{member}` may not change what `{first}` gives in the same statement: pass what `{first}` gives to a function with a `modify` parameter, and call `{member}` there

[Example](../compiler/vyrn-cli/tests/check/only_a_member_that_gives_a_place_may_be_changed_through.vyrn)

## GivenPlaceHolds

the place that `{member}` gives holds {want}, and the value is {got}

[Example](../compiler/vyrn-cli/tests/check/what_a_statement_writes_reads_as_the_writers_own.vyrn)

## GivenPlaceChanged

`{place}` is changed here while this statement holds one of its entries, which may be gone after the change

- Fix: compute the value in a `let` before this statement

[Example](../compiler/vyrn-cli/tests/check/an_entry_may_not_go_while_a_statement_changes_it.vyrn)

## ModifyNotMut

`{fname}` argument {arg} is `modify`, so `{vn}` must be declared `mut`

[Example](../compiler/vyrn-cli/tests/check/rejects_modify_with_immutable_argument.vyrn)

## ModifyTemporary

`{fname}` argument {arg} is `modify`; pass a mutable variable, not a temporary

[Example](../compiler/vyrn-cli/tests/check/rejects_modify_with_temporary_argument.vyrn)

## ModifyEntry

a call cannot change an entry of the map in `{root}` where it lies, because the key may be missing

- Fix: change a copy of the value, and store it with `[key] = ..`

[Example](../compiler/vyrn-cli/tests/check/a_modify_argument_is_an_element_a_store_reaches.vyrn)

## RefinedHandoff

`{fname}` argument {arg} takes {pty} to write, and a write could break the rule of `{aty}`

- Fix: state the rule of `{aty}` in the result clause of `{fname}`, or write into a copy of type {pty}

[Example](../compiler/vyrn-cli/tests/refusals/r286_a_refinement_value_to_a_modify_parameter_of_its_base.vyrn)

## ModifyExactType

`{fname}` argument {arg} is `modify` and needs exactly {pty}, found {aty} (width subtyping is read-only: a wider record could lose fields on write-back)

[Example](../compiler/vyrn-cli/tests/check/rejects_modify_with_wider_record.vyrn)

## ParamConflict

type parameter `{t}` is both {bound} and {aty}

[Example](../compiler/vyrn-cli/tests/check/rejects_inconsistent_type_param.vyrn)

## ExpectedOption

expected Option, found {aty}

## ExpectedResult

expected Result, found {aty}

## Expected

expected {pty}, found {aty}

[Example](../compiler/vyrn-cli/tests/check/row_expected.vyrn)

## StateLiteralInline

`{name}` is module state of type {found}, an array of fixed length, and this use needs {want}

- Fix: write its type: `let {name}: {want} = ..`

[Example](../compiler/vyrn-cli/tests/check/module_state_names_the_growable_type_a_use_needs.vyrn)

## ArgExpected

argument expects {pty}, found {aty}

[Example](../compiler/vyrn-cli/tests/check/a_record_by_position_takes_each_open_field.vyrn)

## ArrayOpReceiver

`{op}` needs a plain array variable as its receiver

## GenImpure

`gen fn {name}` is not comptime-pure: it {reason} ({HINT})

[Example](../compiler/vyrn-cli/tests/check/gen_fn_touching_module_state_is_rejected.vyrn)

## GenImpureVia

`gen fn {name}` is not comptime-pure: it reaches `{cur}` (via {chain}), which {reason} ({HINT})

[Example](../compiler/vyrn-cli/tests/check/rename_and_fsync_are_rejected_in_a_generator_2.vyrn)

## GlobalReadsItself

module state `{own_name}` may not read itself in its own initializer

[Example](../compiler/vyrn-cli/tests/check/initializer_may_not_read_itself.vyrn)

## GlobalReadsLater

initializer of `{own_name}` reads `{name}`, a module-state binding declared later: a global may only read earlier ones

[Example](../compiler/vyrn-cli/tests/check/initializer_may_not_read_a_later_global.vyrn)

## GlobalCalls

initializer of `{own_name}` may not call `{name}`: a module-state initializer runs before `main`, so it may use only literals, operators, built-ins, and functions imported from another module (whose state initializes first)

[Example](../compiler/vyrn-cli/tests/check/initializer_may_not_call_user_function.vyrn)

## ShowReturnsString

`Show`'s `toString` must hand back a String to render through, found {ret}

[Example](../compiler/vyrn-cli/tests/check/a_show_that_is_not_a_string_is_refused.vyrn)

## ExternConsume

extern fn `{func}` parameter `{param}` may not be `consume`: the caller across this boundary is JS, and it releases the String when the call returns

- Fix: take `{param}: String` and store `{param}.copy()`

[Example](../compiler/vyrn-cli/tests/check/an_extern_string_parameter_may_not_be_consume_1.vyrn)

## GoneModule

`{name}` is `{module}`'s: add `import {{ {name} }} from "{module}"`

[Example](../compiler/vyrn-cli/tests/check/a_moved_builtin_names_the_module_it_moved_to_4.vyrn)

## NeedsShow

`{shown}` needs a number, Bool, or String, found {found}

[Example](../compiler/vyrn-cli/tests/refusals/r113_an_interpolated_value_with_no_to_string.vyrn)

## NeedsShowImpl

`{shown}` needs a number, Bool, or String, found {found}: say how it renders with `impl Show for {key}`

[Example](../compiler/vyrn-cli/tests/check/an_implied_impl_needs_every_field_and_reads_it.vyrn)

## NeedsShowHidden

`{shown}` needs a number, Bool, or String, found {found}: `{key}` has a private field, so write an `impl Show for {key} {{}}` in its own module, or one with a `toString` here

[Example](../compiler/vyrn-cli/tests/check/an_implied_impl_needs_every_field_and_reads_it.vyrn)

## LambdaAssignsCapture

a lambda captures by read; it cannot assign to the captured binding `{name}` (line {line})

[Example](../compiler/vyrn-cli/tests/check/cannot_assign_to_captured_binding.vyrn)

## LambdaMutatesCapture

a lambda captures by read; it cannot mutate a field of the captured binding `{name}` (line {line})

[Example](../compiler/vyrn-cli/tests/check/a_lambda_cannot_mutate_a_field_of_a_captured_binding.vyrn)

## LambdaStoresIntoCapture

a lambda captures by read; it cannot store into the captured binding `{name}` (line {line})

[Example](../compiler/vyrn-cli/tests/check/a_lambda_cannot_store_into_a_captured_binding.vyrn)

## LambdaDropsCapture

a lambda cannot `drop` the captured binding `{name}` (line {line})

[Example](../compiler/vyrn-cli/tests/check/cannot_drop_captured_binding.vyrn)

## LambdaConsumesCapture

a lambda cannot consume the captured binding `{name}` (line {line})

[Example](../compiler/vyrn-cli/tests/check/cannot_consume_captured_binding.vyrn)

## LambdaNestsLambda

a lambda body may not contain another lambda literal in v1 (line {line})

[Example](../compiler/vyrn-cli/tests/check/nested_lambda_literal_is_rejected.vyrn)

## ModifyAliased

`{path}` is passed to `{fname}` as `modify` and read again in the same call: a `modify` borrow is exclusive

- Fix: `{root}.copy()` for the second argument
- Fix: or split the call so the two accesses do not overlap

[Example](../compiler/vyrn-cli/tests/check/a_modify_of_module_state_beside_its_element_is_refused.vyrn)

## StateLent

`{callee}` is given `{state}` as `modify`, and {user} uses `{state}` during the call: a `modify` borrow is exclusive

- Fix: use the parameter of `{callee}` in place of `{state}`
- Fix: or take the parameter away and write `{state}` by its name

[Example](../compiler/vyrn-cli/tests/check/a_host_import_may_use_the_module_state_a_call_is_given.vyrn)

## UnterminatedString

unterminated string literal

[Example](../compiler/vyrn-cli/tests/check/row_unterminated_string.vyrn)

## UnterminatedEscape

unterminated escape in string

[Example](../compiler/vyrn-cli/tests/check/row_unterminated_escape.vyrn)

## UnterminatedInterpString

unterminated string in interpolation

[Example](../compiler/vyrn-cli/tests/check/row_unterminated_interp_string.vyrn)

## UnterminatedInterpChar

unterminated character literal in interpolation

[Example](../compiler/vyrn-cli/tests/check/row_unterminated_interp_char.vyrn)

## UnterminatedInterp

unterminated `\{{` interpolation

[Example](../compiler/vyrn-cli/tests/check/row_unterminated_interp.vyrn)

## EmptyInterp

empty `\{{ }}` interpolation

[Example](../compiler/vyrn-cli/tests/check/row_empty_interp.vyrn)

## UnknownEscape

unknown escape `\{other}`

[Example](../compiler/vyrn-cli/tests/check/row_unknown_escape.vyrn)

## IntOutOfRange

integer literal out of range: {text}

[Example](../compiler/vyrn-cli/tests/check/row_int_out_of_range.vyrn)

## NumberTail

a number is decimal digits with an optional fraction and exponent (`1.5e-9`), `0x` and hex digits, or `0b` and binary digits, with a single `_` allowed between two digits

[Example](../compiler/vyrn-cli/tests/check/row_number_tail.vyrn)

## UnexpectedChar

unexpected character {c}

[Example](../compiler/vyrn-cli/tests/check/row_unexpected_char.vyrn)

## ExpectedIdent

expected identifier, found {found}

[Example](../compiler/vyrn-cli/tests/check/a_struct_literal_after_self_names_a_namespace.vyrn)

## TheoremUnproved

theorem `{name}` is not proved: {why}

[Example](../compiler/vyrn-cli/tests/refusals/r227_omega_refuses_a_claim_with_no_linear_proof.vyrn)

## PropByRules

`{name}` is no proposition by its rules: {why}

[Example](../compiler/vyrn-cli/tests/refusals/r381_a_rule_concludes_its_proposition.vyrn)

## ProofUnproved

the proof of `{name}` does not hold: {why}

[Example](../compiler/vyrn-cli/tests/check/a_proof_that_does_not_show_a_word_clause_is_refused.vyrn)

## ProofEmpty

this `proof` block holds no case, so it proves nothing: write `case result => omega` for the result clause, or delete the block

[Example](../compiler/vyrn-cli/tests/check/a_proof_block_holds_a_case.vyrn)

## ResultFalse

the result clause of `{name}`, `{clause}`, is false: `{call}` returns {value}

[Example](../compiler/vyrn-cli/tests/proved/core/unsignedbad.vyrn)

## TacticExpected

expected a tactic (`intro`, `exact`, `apply`, `rw`, `simp`, `ring`, `rfl`, `omega`, `decide`, `induction` or `cases`), found {found}

[Example](../compiler/vyrn-cli/tests/check/a_word_that_is_no_tactic_is_refused.vyrn)

## TopLevelExpected

expected `fn`, `type`, `protocol`, `contract`, `impl`, or `let` at top level, found {found}

[Example](../compiler/vyrn-cli/tests/check/a_test_word_before_no_string_is_no_declaration.vyrn)

## AssocTypeAfterMethods

`type {aname}` must be declared before the methods of `{name}`: an associated type is resolved where it is named, so a signature above it cannot see it

[Example](../compiler/vyrn-cli/tests/check/row_assoc_type_after_methods.vyrn)

## ProjectionReceiver

`fn {name}` returns `{want} T`, so its receiver must be `{want} self`: the result is a place inside the receiver, and the two capabilities name one access

[Example](../compiler/vyrn-cli/tests/check/a_result_capability_must_match_the_receiver.vyrn)

## ContractMemberExpected

expected `let` or `fn` in contract `{name}`, found {found} (a contract member is `let name: Type [= default]`, `fn name(..) -> T [= default]`, or the open rule `fn *(..) -> T`)

[Example](../compiler/vyrn-cli/tests/check/row_contract_member_expected.vyrn)

## ContractOpenRuleTwice

contract `{name}` already has an open rule (line {line}): a contract has at most one

[Example](../compiler/vyrn-cli/tests/check/a_second_open_rule_is_rejected.vyrn)

## ContractMemberFormChange

contract `{name}` declares `{member}` as both a value and a function (line {line}): alternative signatures are alternatives, not a change of member form

[Example](../compiler/vyrn-cli/tests/check/row_contract_member_form_change.vyrn)

## ContractMemberTwice

contract `{name}` already declares `{member}` (line {line}): only `fn` members may have alternative signatures

[Example](../compiler/vyrn-cli/tests/check/duplicate_contract_members_are_rejected.vyrn)

## ContractMemberNeedsType

contract member `{name}` needs a type: write `let {name}: Type` (a contract states the shape of an export, so the type is never inferred)

[Example](../compiler/vyrn-cli/tests/check/a_contract_member_must_declare_its_type.vyrn)

## ContractMemberParams

contract member `{name}` cannot take `(..)`: only the open rule `fn *(..)` may leave its parameters open, because a named member's arity is part of what the name promises

[Example](../compiler/vyrn-cli/tests/check/row_contract_member_params.vyrn)

## ContractOpenRuleDefault

a contract's open rule cannot have a default: it describes the shape of exports whose names the contract does not know, so there is no absent member for a default to supply

[Example](../compiler/vyrn-cli/tests/check/row_contract_open_rule_default.vyrn)

## ImplAssocTypeOrder

`type {aname} = ..` must be declared before the methods of `impl {protocol} for {ty}`: an associated type is resolved where it is named, so a method above it cannot see it

[Example](../compiler/vyrn-cli/tests/check/row_impl_assoc_type_order.vyrn)

## ImplAssocTypeClash

`type {aname}` collides with the `{aname}` this impl's head binds: an associated type and a type variable are different things and cannot share a name

[Example](../compiler/vyrn-cli/tests/check/row_impl_assoc_type_clash.vyrn)

## ConsumeResult

a result is owned by its caller already: `-> consume T` is spelled `-> T`

[Example](../compiler/vyrn-cli/tests/check/a_consume_result_is_spelled_arrow_t.vyrn)

## ImportStarAs

expected `as` after `import *`, found {found}

[Example](../compiler/vyrn-cli/tests/check/row_import_star_as.vyrn)

## ImportStarFrom

expected `from` after `import * as {ns}`, found {found}

[Example](../compiler/vyrn-cli/tests/check/row_import_star_from.vyrn)

## ImportEmpty

an import must name at least one binding: `import {{ name }} from ".."`

[Example](../compiler/vyrn-cli/tests/check/row_import_empty.vyrn)

## ImportFrom

expected `from` after the import list, found {found}

[Example](../compiler/vyrn-cli/tests/check/row_import_from.vyrn)

## ImportPathExpected

expected a module path string or a generator call after `from`, found {found}

[Example](../compiler/vyrn-cli/tests/check/row_import_path_expected.vyrn)

## InlineWhereBase

an inline field `where` refines one record's fields, so the base of `type {name}` must be exactly `{{ .. }}`: a merge (`&`) cannot carry refinements

[Example](../compiler/vyrn-cli/tests/check/an_inline_refinement_on_a_merged_record_is_a_diagnostic_not_a_panic.vyrn)

## LazyAnonymous

a `lazy` field needs a named record type (`type T = {{ field: lazy U }}`); an anonymous record has no declaration to defer against

[Example](../compiler/vyrn-cli/tests/check/row_lazy_anonymous.vyrn)

## WhereAnonymous

an inline field `where` needs a named record type (`type T = {{ field: .. where .. }}`); an anonymous record has no name to attach the refinement to

[Example](../compiler/vyrn-cli/tests/check/inline_where_outside_a_type_decl_is_an_error.vyrn)

## ForallForm

a `forall` stands only as a frame conjunct of a result clause: `forall j: K, j != k ==> f(s, j) == f(old(s), j)`, or `forall j: K, f(s, j) == f(old(s), j)` for every key, where `k` is a parameter and `s` a `modify` parameter, or as what the result has at each key of an argument, `forall j: K, f(s, j) ==> g(value, j)`

[Example](../compiler/vyrn-cli/tests/refusals/r203_a_forall_outside_a_result_clause.vyrn)

## BoundedForm

a quantifier `all(k in a..b, P)` or `any(k in a..b, P)` stands only as a conjunct of a loop invariant or a result clause, guarded by `value ==>` or `!value ==>` where the result is a `Bool`, or by `value == N ==>` where `N` is a variant of it, as `None` is of an `Option`, and `P` is a conjunction of comparisons of `Int64` sums and of calls that answer `Bool`, negated or not, whose arguments are names and elements `xs[k]`, `xs[k + 1]` or `xs[k - 1]`

[Example](../compiler/vyrn-cli/tests/refusals/r316_a_quantifier_is_only_a_clause_conjunct.vyrn)

## FrameOfBody

the `forall` frame of `{name}` needs an `intrinsic` declaration: the prover cannot show a body keeps it, and it is no run-time check

[Example](../compiler/vyrn-cli/tests/refusals/r205_a_frame_of_a_body.vyrn)

## LazyWhere

a `lazy` field may not carry an inline `where`: name the refinement type and defer that (`field: lazy Body`)

[Example](../compiler/vyrn-cli/tests/check/row_lazy_where.vyrn)

## PartShape

`{name}` is a named part, read as `v.{name}`: write it `fn {name}(modify self) -> modify T`, with a body of one `return` of a field or an element of `self`, which it names once

[Example](../compiler/vyrn-cli/tests/check/a_named_part_is_one_place_of_self.vyrn)

## PartOfItself

the named part `{name}` is a place inside itself

[Example](../compiler/vyrn-cli/tests/check/a_named_part_is_one_place_of_self.vyrn)

## PartOutside

`{ty}` has no `{name}`: it is an element past the end of an array of {len}

[Example](../compiler/vyrn-cli/tests/check/a_named_part_past_the_end_is_refused.vyrn)

## FreeFnCapability

`fn {name}` cannot return a capability: a projection's result is a place inside its receiver, and a free function has none. Declare it on an `impl`.

[Example](../compiler/vyrn-cli/tests/check/a_free_function_cannot_return_a_capability.vyrn)

## ExportedExternBody

an exported extern needs a body: a body-less `extern fn` is an import

[Example](../compiler/vyrn-cli/tests/check/row_exported_extern_body.vyrn)

## ExternBody

an `extern fn` has no body

[Example](../compiler/vyrn-cli/tests/check/row_extern_body.vyrn)

## IntrinsicOutsideStd

`intrinsic fn {name}` is declared outside std: only a std module may declare a function the machine supplies

- Fix: declare `{name}` with a body

[Example](../compiler/vyrn-cli/tests/check/an_intrinsic_outside_std_is_refused.vyrn)

## IntrinsicTypeOutsideStd

`intrinsic type {name}` is declared outside std: only a std module may declare a type the compiler supplies

[Example](../compiler/vyrn-cli/tests/check/an_intrinsic_type_outside_std_is_refused.vyrn)

## IntrinsicTheoremOutsideStd

`intrinsic theorem {name}` is declared outside std: only a std module may state a theorem the logic takes with no proof

- Fix: prove `{name}`: `theorem {name}(..) where .. {{ tactics }}`

[Example](../compiler/vyrn-cli/tests/check/an_intrinsic_theorem_outside_std_is_refused.vyrn)

## UnknownEffect

`{word}` in the `effects` of `{name}` names no effect

[Example](../compiler/vyrn-cli/tests/check/an_unknown_effect_word_on_a_parameter_is_refused.vyrn)

## NestingTooDeep

nesting exceeds {max} levels

[Example](../compiler/vyrn-cli/tests/check/row_nesting_too_deep.vyrn)

## AwaitNotCall

`await` marks a call: write `await f(..)`

[Example](../compiler/vyrn-cli/tests/check/an_await_before_no_call_is_refused.vyrn)

## ForkNotCall

`fork` starts a call in a task of its own, and `{operand}` is no call

[Example](../compiler/vyrn-cli/tests/check/a_fork_before_no_call_is_refused.vyrn)

## GlobalNeedsInit

module state `{name}` needs an initializer: write `let {name} = <value>` (top-level `let` has no default value)

[Example](../compiler/vyrn-cli/tests/check/top_level_let_requires_initializer.vyrn)

## LetMutPattern

`let mut {variant}(..)`: a pattern binder is a borrow of the scrutinee's payload; bind it, then `copy()` what you mutate

[Example](../compiler/vyrn-cli/tests/check/a_refutable_let_refuses_mut.vyrn)

## LetMutTuple

a pattern binds names that do not change: write `let (a, b) = ..`, then `let mut` for the one you change

[Example](../compiler/vyrn-cli/tests/check/a_let_mut_takes_no_tuple.vyrn)

## LetAlternatives

a `let` pattern takes no `|`: the rest of the block is its one body, so ask with `if let` or `match`

[Example](../compiler/vyrn-cli/tests/check/row_let_alternatives.vyrn)

## LetElseFalls

the `else` of a `let` must leave the block: end it with `return`, `break`, `continue` or a call that never returns

[Example](../compiler/vyrn-cli/tests/check/row_let_else_falls.vyrn)

## LetEmptyVariant

`let {variant}()` binds nothing: a payload-free variant is a question, and `if let`/`match` are how it is asked

[Example](../compiler/vyrn-cli/tests/check/a_refutable_let_that_binds_nothing_is_refused.vyrn)

## IndexAssignTarget

the left side of an index assignment `[i] = ..` must be an array variable, a record field, or an array element

[Example](../compiler/vyrn-cli/tests/check/row_index_assign_target.vyrn)

## FieldAssignTarget

the left side of `[i].field = ..` must be an array variable, a record field, or an array element

[Example](../compiler/vyrn-cli/tests/check/index_field_assign_on_non_variable_array_is_rejected.vyrn)

## PushNoPlace

this `push` has no place to write back to, so it would silently do nothing. Its receiver must be an assignable place: a variable (`xs.push(v)`), or a record field or an array element of one (`r.xs.push(v)`, `a[i].xs.push(v)`), not a temporary. `m.getOrInsert(k, []).push(v)` changes an entry of a map.

[Example](../compiler/vyrn-cli/tests/check/push_on_a_temporary_is_rejected_not_silently_dropped.vyrn)

## DefaultNoPlace

`a ?? b` is a value, so a change of it would be lost

- Fix: `m.getOrInsert(k, b)` gives the entry of a map to change, and adds `b` if the key is missing

[Example](../compiler/vyrn-cli/tests/check/a_change_of_a_value_or_its_default_is_refused.vyrn)

## PatRangeEnd

a range in a pattern ends at an integer or a byte literal, found {found}

[Example](../compiler/vyrn-cli/tests/check/a_range_ends_at_a_literal.vyrn)

## UnexpectedToken

unexpected token in expression: {found}

[Example](../compiler/vyrn-cli/tests/check/row_unexpected_token.vyrn)

## InInterpolation

in interpolation: {detail}

[Example](../compiler/vyrn-cli/tests/check/a_refusal_in_a_tagged_hole_points_at_the_tag.vyrn)

## InterpolationTrailing

unexpected tokens after interpolation expression `{src}`

[Example](../compiler/vyrn-cli/tests/check/row_interpolation_trailing.vyrn)

## ProtocolCallNoValue

`{receiver}::{protocol}` names the protocol of a method call and is not a value; write `{receiver}::{protocol}.method(..)`

[Example](../compiler/vyrn-cli/tests/check/a_protocol_call_with_no_method_names_its_receiver.vyrn)

## IfLetExpr

`if let` is a statement, not an expression: use `match` to bind a pattern in an expression position

[Example](../compiler/vyrn-cli/tests/check/if_let_as_expression_is_rejected_with_a_match_hint.vyrn)

## IfExprStatements

an `if` used as an expression takes a single expression in each branch, not statements: use the statement form or a function for multi-statement branches

[Example](../compiler/vyrn-cli/tests/check/statements_in_an_expression_if_branch_are_rejected.vyrn)

## FloorCannotInclude

artifact `{artifact}` ({target}) cannot include `{module}`: {what}

## FormatterInvariant

internal formatter error: output would change the parse (source left unchanged)

## DeriveWroteDerive

a `toJson` or `fromJson` generator wrote a `toJson` or `fromJson` call

## AudienceCannotImport

`{importer}` is {from} and cannot import `{imported}`, which is {to}

## ImplAwayFromType

`impl {protocol} for {ty}` must be declared in `{home}`, the module that declares `{key}`

[Example](../compiler/vyrn-cli/tests/refusals/r77_an_impl_of_a_kernel_protocol_outside_its_types_module.vyrn)

## ImplAwayFromPackages

`impl {protocol} for {ty}` is refused: an impl lives in the package that declares `{protocol}` or the one that declares `{ty}`; wrap `{ty}` in a record of this package

[Example](../compiler/vyrn-cli/tests/check/an_operator_over_two_foreign_types_is_refused.vyrn)

## OperatorStated

`{protocol}` cannot state an `operator`: the language's protocols state each of them, and a type implements theirs

[Example](../compiler/vyrn-cli/tests/check/only_the_language_states_an_operator.vyrn)

## LogicValue

a `{ty}` exists only in proofs, and a run-time body cannot hold one

[Example](../compiler/vyrn-cli/tests/refusals/r173_a_run_time_body_holds_a_logic_value.vyrn)

## ImplOfFromNat

`impl FromNat for {ty}` is refused: a literal builds a value through a natural number, which exists only in proofs until Vyrn has run-time big naturals, and a `{ty}` exists at run time

## LengthFieldAndImpl

`impl Length for {ty}` is refused: `{ty}` has a field `length`, and `x.length` reads one or the other

## GenImportsDeep

generator imports nest more than {max} deep: a generator likely imports itself with a growing argument

[Example](../compiler/vyrn-cli/tests/refusals/gen/r84_a_generator_output_that_calls_its_generator_deeper.vyrn)

## ImportCycle

import cycle: {cycle} -> {key}

## CannotLoad

cannot load `{key}`: {why}

## NoStdModule

std has no module `{module}`

[Example](../compiler/vyrn-cli/tests/refusals/r415_an_import_of_no_std_module.vyrn)

## MovedStdModule

std has no module `{module}`: import {homes}

[Example](../compiler/vyrn-cli/tests/refusals/r416_an_import_of_a_name_from_another_std_module.vyrn)

## LawLost

`{name}` no longer promises `{clause}`, which `{lock}` records and a caller outside the build may rest on

- Fix: `vyrn laws accept` records the weaker law

## LawRequired

`{name}` requires `{clause}` of `{param}`, which `{lock}` does not record and a caller outside the build may not prove

- Fix: `vyrn laws accept` records the stronger requirement

## DeclaredByBoth

`{name}` is declared by both `{first}` and `{second}`

[Example](../compiler/vyrn-cli/tests/check/an_import_of_a_theorem_is_held_to_its_export.vyrn)

## DeclaredByBothLinked

`{name}` is declared by both `{first}` and `{second}`, and the link renames neither apart: a module sees both, or the name keeps its spelling, as an `extern` does

[Example](../compiler/vyrn-cli/tests/check/one_module_imports_a_name_two_modules_export.vyrn)

## SourceTooLong

src_len {src_len} exceeds the input buffer

## NotUtf8

the source is not valid UTF-8

## UnicodeEscapeBrace

`\u` must be followed by `{{HEX}}`

[Example](../compiler/vyrn-cli/tests/check/row_unicode_escape_brace.vyrn)

## UnterminatedUnicodeEscape

unterminated `\u{{` escape

[Example](../compiler/vyrn-cli/tests/check/row_unterminated_unicode_escape.vyrn)

## UnicodeEscapeDigits

`\u{{}}` needs hex digits

[Example](../compiler/vyrn-cli/tests/check/row_unicode_escape_digits.vyrn)

## UnicodeEscapeScalar

invalid Unicode scalar in `\u{{}}`

[Example](../compiler/vyrn-cli/tests/check/row_unicode_escape_scalar.vyrn)

## UnterminatedByte

unterminated byte literal

[Example](../compiler/vyrn-cli/tests/check/row_unterminated_byte.vyrn)

## EmptyByte

empty byte literal; a byte literal holds exactly one byte, e.g. 'a' or '\x0a'

[Example](../compiler/vyrn-cli/tests/check/row_empty_byte.vyrn)

## UnterminatedByteEscape

unterminated byte escape

[Example](../compiler/vyrn-cli/tests/check/row_unterminated_byte_escape.vyrn)

## ByteHexDigits

`\x` needs two hex digits

[Example](../compiler/vyrn-cli/tests/check/row_byte_hex_digits.vyrn)

## UnknownByteEscape

unknown byte escape `\{other}`

[Example](../compiler/vyrn-cli/tests/check/row_unknown_byte_escape.vyrn)

## ByteNewline

raw newline in byte literal; write '\n'

[Example](../compiler/vyrn-cli/tests/check/row_byte_newline.vyrn)

## ByteNotAscii

byte literal must be a single ASCII byte; write the UTF-8 bytes explicitly

[Example](../compiler/vyrn-cli/tests/check/row_byte_not_ascii.vyrn)

## SingleQuotedString

single-quoted strings are not allowed: '..' is a single byte (e.g. 'a', '\n', '\x41'); use ".." for text

[Example](../compiler/vyrn-cli/tests/check/row_single_quoted_string.vyrn)

## SettingNotExported

a build sets a `setting` from outside its module, so it is exported: `export setting name: Bool = false`

[Example](../compiler/vyrn-cli/tests/check/a_setting_is_exported.vyrn)

## ModuleToFirst

`export module to` names who may import the file, so it stands once, before the first declaration

[Example](../compiler/vyrn-cli/tests/check/module_to_stands_first.vyrn)

## ModuleStateExport

module state is not exportable: export accessor functions (a top-level `let` is module-private in every module)

[Example](../compiler/vyrn-cli/tests/check/export_let_is_rejected_with_a_named_diagnostic.vyrn)

## ExportNeedsDecl

`export` must be followed by `fn`, `type`, `protocol`, `contract`, `setting`, `extern fn`, `gen fn`, `mut fn`, or `theorem`

[Example](../compiler/vyrn-cli/tests/check/row_export_needs_decl.vyrn)

## ExportToExtern

an `extern fn` takes no `export to`: the JS host imports it, not a module

[Example](../compiler/vyrn-cli/tests/check/row_export_to_extern.vyrn)

## ForeignExport

a declaration of another language cannot be exported: the module that declares it holds what the program trusts about the library. Export a function that calls it, or give a type an `extern "name" impl`, which says that the library ends its values

[Example](../compiler/vyrn-cli/tests/check/row_foreign_export.vyrn)

## ForeignImpl

`extern impl` of `{of}`, which is no type of a library: declare `extern "name" type {of}` in this module

[Example](../compiler/vyrn-cli/tests/check/row_foreign_impl.vyrn)

## ForeignParamType

foreign function `{func}` parameter `{param}` has type {ty}, which has no form in another language (allowed: integers, Float64, Float32, Bool, String, an Option of these, an Array of integers or floats, a foreign type of this module, an Option of one, a foreign record of this module, an Array of one, and a function that takes these, an Option only of a foreign type, and returns a number, a Bool, a String or nothing)

[Example](../compiler/vyrn-cli/tests/check/row_foreign_impl.vyrn)

## ForeignFieldType

record `{record}` of another language has the field `{field}` of type {ty}, which has no form there (allowed: integers, Float64, Float32, Bool, a fixed array of these such as Array<Float32, 4>, and a record that is declared the same way above this one)

[Example](../compiler/vyrn-cli/tests/check/row_foreign_record.vyrn)

## ForeignFieldRule

the field `{field}` of `{record}` has a rule, and a record of another language can have none: the library can write any value there. Check the value where the program uses it

[Example](../compiler/vyrn-cli/tests/check/row_foreign_record.vyrn)

## ForeignReturnType

foreign function `{func}` returns {ty}, which has no form in another language (allowed: integers, Float64, Float32, Bool, String, an Array of integers or floats, a foreign type of this module, a foreign record of this module, an Array of one, an Option or a Result of these, and nothing)

[Example](../compiler/vyrn-cli/tests/check/row_foreign_record.vyrn)

## ForeignEffects

foreign function `{func}` has an `effects` clause other than `effects waits`, which makes the call on another thread: what else a library does, nothing can check

[Example](../compiler/vyrn-cli/tests/check/row_foreign_waits.vyrn)

## ForeignWaitsFunction

foreign function `{func}` has `effects waits`, so another thread makes its call, and no other thread may run the function that `{param}` lends. Leave out the clause, or the parameter

[Example](../compiler/vyrn-cli/tests/check/row_foreign_waits.vyrn)

## ForeignModify

foreign function `{func}` parameter `{param}` may not be `modify` of {ty}: the library has no way to replace a String. Take `modify Array<UInt8>`, a buffer it fills

[Example](../compiler/vyrn-cli/tests/check/row_foreign_signature.vyrn)

## ForeignConsume

foreign function `{func}` parameter `{param}` may not be `consume`: the library borrows the bytes for the call and does not free them

[Example](../compiler/vyrn-cli/tests/check/row_foreign_signature.vyrn)

## ForeignLibrary

no library `{library}`: name it under `libraries` in vyrn.json, with `by`, the module that builds it

[Example](../compiler/vyrn-cli/tests/check/row_foreign_library.vyrn)

## AnnotationTarget

an annotation sits on a `type` declaration, a field, a variant, a function, a parameter of one or a `test`

[Example](../compiler/vyrn-cli/tests/check/row_annotation_target.vyrn)

## ParamDefault

only a function with a body gives a parameter a default: an `extern fn`, an `intrinsic fn`, a projection, a protocol's member and an impl of one take every argument

[Example](../compiler/vyrn-cli/tests/check/a_default_needs_a_function_with_a_body.vyrn)

## DocAnonymous

a `///` doc on a field needs the outermost record of a `type` declaration; name this record type and document it there, or write `//`

[Example](../compiler/vyrn-cli/tests/check/a_field_doc_needs_a_named_record.vyrn)

## AnnotationAnonymous

an annotation on a field needs the outermost record of a `type` declaration; an anonymous record has no declaration to carry it

[Example](../compiler/vyrn-cli/tests/check/row_annotation_anonymous.vyrn)

## LambdaNotHere

`{form} ...` is not a lambda here; a lambda takes its parameters before an arrow

- Fix: {fix}

[Example](../compiler/vyrn-cli/tests/check/row_lambda_not_here.vyrn)

## ArgNameHere

an argument has a name only in a call of a function

- Fix: leave the name out

[Example](../compiler/vyrn-cli/tests/check/a_fallible_value_takes_no_argument_names.vyrn)

## ArgNamesNothing

`{name}` is not a declared function, so its arguments have no names

- Fix: leave the names out

[Example](../compiler/vyrn-cli/tests/check/argument_names_a_call_cannot_have.vyrn)

## ArgNamesCase

`{name}(..)` takes its values without names

- Fix: {fix}

[Example](../compiler/vyrn-cli/tests/check/a_case_takes_its_values_without_names.vyrn)

## ArgNoParam

`{name}` has no parameter `{arg}`; it has {has}

[Example](../compiler/vyrn-cli/tests/check/argument_names_a_call_cannot_have.vyrn)

## ArgGivenTwice

the call gives `{arg}` of `{name}` twice

[Example](../compiler/vyrn-cli/tests/check/argument_names_a_call_cannot_have.vyrn)

## ArgBeforeNamed

an argument without a name comes before those with one

[Example](../compiler/vyrn-cli/tests/check/an_argument_without_a_name_comes_first.vyrn)

## ArgLeftOut

the call of `{name}` gives no `{arg}`

[Example](../compiler/vyrn-cli/tests/check/argument_names_a_call_cannot_have.vyrn)

## ArgSkipsDefault

the call of `{name}` leaves out `{arg}`, whose default is no literal, and gives a later one

- Fix: give `{arg}` too

[Example](../compiler/vyrn-cli/tests/check/argument_names_a_call_cannot_have.vyrn)

## SkeletonDetail

`vyrn".."` skeleton does not parse: {detail}

[Example](../compiler/vyrn-cli/tests/check/row_skeleton_detail.vyrn)

## SkeletonUnparsable

`vyrn".."` skeleton does not parse as Vyrn code

[Example](../compiler/vyrn-cli/tests/check/row_skeleton_unparsable.vyrn)

## ImportNamespaceBuiltin

`{spec}` cannot be imported as a namespace (`import * as`): its names are builtins; import them by name or use them directly

## GenImportConstArgs

generator import `{name}(..)` needs compile-time-constant arguments (v1: string / integer / boolean literals)

## GenImportNotGen

`{name}` is not an imported `gen fn`: a generator import target must be an exported `gen fn` in a module this file imports

## GenImportArity

generator `{name}` takes {want} argument(s), got {got}

[Example](../compiler/vyrn-cli/tests/check/a_generator_annotation_takes_its_arguments.vyrn)

## GenImportNotCode

generator `{name}` returns `{ret}`; an imported generator returns `Code`

## GenModuleReread

cannot re-read generator module `{module}`: {why}

## IslandRow

{sentence}

[Example](../compiler/vyrn-cli/tests/check/a_pattern_refusal_stands_inside_it.vyrn)

## GenFailed

generator `{name}({args})` failed: {trap}

[Example](../compiler/vyrn-cli/tests/refusals/gen/r74_a_name_that_is_no_identifier.vyrn)

## NamespaceBoundTwice

namespace `{ns}` is bound twice in this module

## NamespaceCollides

namespace `{ns}` collides with a top-level declaration or import of the same name in this module

## ImportedTwice

`{local}` is imported twice into this module

## AliasClashes

import alias `{local}` clashes with a top-level declaration of the same name in this module

## ImportedUnderAlias

`{orig}` is not in scope: it was imported as `{local}`; use that name (or import `{orig}` too)

[Example](../compiler/vyrn-cli/tests/check/a_theorem_names_no_function_its_imports_hide.vyrn)

## NamespaceNoMember

namespace `{ns}` (module `{target}`) has no exported member `{member}`: namespaces reach exported declarations only, one level deep

[Example](../compiler/vyrn-cli/tests/refusals/r93_a_namespace_member_the_module_does_not_export.vyrn)

## NotNamespace

`{ns}` is not an in-scope namespace

## DotCallsFunction

`{recv}.{name}(..)` is refused: `{name}` is a plain function, and a dot call reaches only its receiver type's own functions and protocol members; call `{name}({recv}, ..)`

[Example](../compiler/vyrn-cli/tests/check/a_dot_call_of_a_plain_function_is_refused.vyrn)

## StaticByDot

`{ty}.{name}` takes no `self`, so a dot call cannot call it; write `{ty}.{name}(..)`

[Example](../compiler/vyrn-cli/tests/check/a_value_takes_no_type_arguments.vyrn)

## AmbiguousOwned

`{recv}.{name}(..)` is ambiguous: `{ty}` has its own `{name}`, and protocol `{protocol}` declares one; write `{recv}::{ty}.{name}(..)` or `{recv}::{protocol}.{name}(..)`

[Example](../compiler/vyrn-cli/tests/check/a_dot_call_both_an_impl_and_a_protocol_answer_is_refused.vyrn)

## OwnedAwayFromType

`impl {ty} {{ .. }}` is refused here: a type's own functions live in the module that declares it, `{module}`

[Example](../compiler/vyrn-cli/tests/check/an_impl_block_away_from_its_type_is_refused.vyrn)

## OwnedNamesField

`{ty}.{name}` is refused: `{ty}` has a field `{name}`, and `.{name}` on a `{ty}` names one or the other

[Example](../compiler/vyrn-cli/tests/check/a_method_named_like_a_field_is_refused.vyrn)

## StaticUnbound

`{tp}.{name}(..)` calls a static member of `{tp}`'s bound, and `{tp}` has no bound: bound it by a protocol that declares `{name}`

[Example](../compiler/vyrn-cli/tests/refusals/r368_a_static_call_on_an_unbound_type_parameter.vyrn)

## TypeLacksFunction

`{ty}` has no function `{name}`: no `impl {ty}` in `{module}` declares one

[Example](../compiler/vyrn-cli/tests/check/a_type_whose_impl_lacks_the_function_is_refused.vyrn)

## NamespaceDepth

`{path}` goes two levels into a namespace, which is one level deep

[Example](../compiler/vyrn-cli/tests/check/a_namespace_is_one_level_deep.vyrn)

## NamespaceNotValue

namespace `{name}` is not a value

[Example](../compiler/vyrn-cli/tests/check/a_namespace_passed_as_an_argument_is_not_a_value.vyrn)

## NotExported

`{name}` exists in `{target}` but is not exported: add `export` to its declaration

[Example](../compiler/vyrn-cli/tests/check/an_annotation_writes_with_its_declarations_visibility.vyrn)

## SettingImported

`{name}` of `{target}` is a setting, which only its own module reads: export a function that returns it

[Example](../compiler/vyrn-cli/tests/check/a_setting_that_is_imported_is_refused.vyrn)

## ModuleOnlyTo

`{target}` may be imported only by {importers}

[Example](../compiler/vyrn-cli/tests/check/foreign_c_helpers_are_fenced.vyrn)

## ExportedOnlyTo

`{name}` is exported from `{target}` only to {importers}

## NotDefinedIn

`{name}` is not defined in `{target}` (it lives in `{def_module}`)

[Example](../compiler/vyrn-cli/tests/refusals/r95_an_import_of_a_name_another_module_defines.vyrn)

## TargetLacks

`{target}` does not define `{name}`

[Example](../compiler/vyrn-cli/tests/refusals/r96_an_import_of_a_name_no_module_defines.vyrn)

## NotImported

{what} `{name}` is defined in `{def_module}` but not imported here: add it to an `import {{ .. }} from` list

[Example](../compiler/vyrn-cli/tests/check/an_unimported_print_beside_a_loaded_std_module_is_refused.vyrn)

## MemberNotImported

`{name}` is a member of the protocol `{protocol}`, which is not imported here: add `import {{ {protocol} }} from "{module}"`{others}

[Example](../compiler/vyrn-cli/tests/check/a_member_of_no_imported_protocol_names_the_import.vyrn)

## MockOutsideTest

`{verb}` is only available inside a `test` block, and `{name}` calls it

[Example](../compiler/vyrn-cli/tests/refusals/r382_a_mock_outside_a_test.vyrn)

## MockNoFunction

`{verb}` takes the name of a declared function first

[Example](../compiler/vyrn-cli/tests/refusals/r383_a_mock_of_a_value.vyrn)

## MockGen

`{verb}` cannot stand for `{name}`, a `gen fn`: it runs in the compiler, before any test

[Example](../compiler/vyrn-cli/tests/refusals/r385_a_mock_of_a_generator.vyrn)

## MockManyBodies

`{verb}` cannot stand for `{name}`: it is generic or takes a function, so the program holds a body of it for each use

- Fix: `{verb}` a function that calls `{name}`

[Example](../compiler/vyrn-cli/tests/refusals/r384_a_mock_of_a_generic_function.vyrn)

## MockTakesFn

`{verb}` cannot stand for `{name}`: its `{param}` holds a function, and a function type may not take one

- Fix: `{verb}` a function that calls `{name}`

[Example](../compiler/vyrn-cli/tests/refusals/r386_a_mock_of_a_function_that_takes_a_handler.vyrn)

## Consumed

`{read}` is {what} here but was already consumed by {by} on line {l}
  (a `consume` parameter takes ownership; the value can't be used afterward)

[Example](../compiler/vyrn-cli/tests/check/consumed_a_drop.vyrn)

## DroppedAfterConsume

`{read}` is dropped here but was already consumed by {by} on line {l}

[Example](../compiler/vyrn-cli/tests/refusals/r20_drop_after_consume.vyrn)

## Moved

`{s}` was moved here into {by}
line {here}: ... and `{s}` is {what} again here

- Fix: `{s}.copy()` if both sides need a value

[Example](../compiler/vyrn-cli/tests/check/moved_a_builtins_sink.vyrn)

## Released

`{s}` is {what} here after it was released

## AliasRead

`{place}` {written} while `{s}` still reads out of it
line {here}: ... and `{s}` is {what} again here

- Fix: `{src}.copy()` on line {at}, so `{s}` is a value of its own

[Example](../compiler/vyrn-cli/tests/check/a_push_onto_a_row_refuses_a_borrow_of_the_row.vyrn)

## StateCaptured

`{place}` {written} while the function given to {by} still reads it at line {here}

- Fix: copy it to a name of its own before this line, `let own = {place}.copy()`, and read `own` in the function

[Example](../compiler/vyrn-cli/tests/check/a_function_called_after_a_wait_reads_no_module_state.vyrn)

## OperandChanged

`{s}` is {what} here, but a later part of the same expression changes it first

- Fix: `{s}.copy()`, so the value from before the change is used
- Fix: a `let` before this line for the part that changes `{s}`, so the changed value is used

[Example](../compiler/vyrn-cli/tests/check/an_operand_that_a_later_one_changes_is_refused_where_it_owns_heap.vyrn)

## ConsumedAndPassed

`{s}` is consumed by {by}, and `{o}` is passed to the same call, so the callee could read what it frees

- Fix: `{s}.copy()` for the `consume` parameter

[Example](../compiler/vyrn-cli/tests/refusals/r44_consume_and_read_in_one_call.vyrn)

## StateRead

`{place}` {written} while `{s}` still reads out of it
line {here}: ... and `{s}` is {what} again here

[Example](../compiler/vyrn-cli/tests/refusals/r116_module_state_passed_to_a_call_that_stores_into_it.vyrn)

## WholeWithHole

`{s}{path}` was taken out of `{s}` here
line {here}: ... and `{s}` is used as a whole here, with the hole still in it

- Fix: `{s}{path}.copy()` on line {l} if `{s}` is still needed whole
- Fix: write `{s}{path}` back before this line

[Example](../compiler/vyrn-cli/tests/refusals/r48_read_whole_with_a_hole.vyrn)

## ReadInHole

`{s}{h}` was moved here into `consume`
line {here}: ... and `{s}{h}` is used again here

- Fix: `{s}{h}.copy()` if both sides need a value

[Example](../compiler/vyrn-cli/tests/check/moved_a_prefix_takes_hole.vyrn)

## StoreUnderHole

`{s}{h}` was moved here into `consume`
line {here}: ... and `{s}{path}` is written here, under the hole

[Example](../compiler/vyrn-cli/tests/refusals/r115_a_store_under_a_hole.vyrn)

## DropWithHole

`{s}` may not be dropped: `{s}{h}` was taken out of it on line {l}, and `drop` releases the whole binding

- Fix: write `{s}{h}` back before the `drop`, so the binding is whole again
- Fix: delete the `drop`: the block's exit releases each part still here, and not the whole

[Example](../compiler/vyrn-cli/tests/refusals/r22_drop_with_a_hole.vyrn)

## ReleasedWithHole

{info} is released whole although a `consume` took `{h}` out of it

## StoreOverMustUse

`{s}` holds a must-use value, and a store over it would release it undisposed

- Fix: dispose of the old value first: `drop` it, `close` it, or hand it to a `consume` parameter

[Example](../compiler/vyrn-cli/tests/refusals/r89_a_store_over_a_held_must_use_value.vyrn)

## HeldAtExit

{info} is still held at {exit}: no release is placed for it

## HeldAtArmEnd

{info} is still held where its arm ends: no release is placed for it

## JoinHole

{info} has a `consume` hole on one edge of a join and not on another

## LoopMoved

`{s}` is consumed by {by} inside a loop, so it would be used again on the next iteration

[Example](../compiler/vyrn-cli/tests/check/consume_in_a_loop_a_while_condition.vyrn)

## LoopBound

{info} is bound inside a loop that would use it again on the next turn

[Example](../compiler/vyrn-cli/tests/refusals/r119_a_name_moved_before_a_loop_and_bound_inside_it.vyrn)

## LoopHole

`{s}{h}` is consumed by `consume` inside a loop, so it would be used again on the next iteration

- Fix: `{s}{h}.copy()` if both sides need a value

[Example](../compiler/vyrn-cli/tests/check/consume_in_a_loop_a_take_of_a_projection.vyrn)

## LoopHoleAt

{info} has a `consume` hole at a loop's back edge it did not have at entry

## NeverDisposed

`{s}` is {a} `{ty}` and is never disposed

[Example](../compiler/vyrn-cli/tests/check/a_stream_under_an_alias_is_still_disposed.vyrn)

## DisposedTwice

`{s}` is {a} `{ty}` and is disposed more than once

[Example](../compiler/vyrn-cli/tests/refusals/r31_stream_disposed_twice.vyrn)

## OwedDeclared

`{ty}` declares `impl MustUse`, so a value of it must be handed on by name on every path: passed to a `consume` parameter, forwarded by returning it, or released with `drop {s}`

## OwedUnnamed

a `_` binder gives the `{ty}` no name to hand on: bind a name, such as `t`, and pass `t` to a `consume` parameter, return it, or release it with `{release}`

## OwedHeld

`{by}` declares `impl MustUse` and a `{ty}` holds one, so the `{ty}` must be handed on by name on every path: passed to a `consume` parameter, forwarded by returning it, or released with `drop {s}`, which releases what it holds

## LeftUnreached

`{s}` does not reach every element of `{of}`: a `break` or a `return` leaves the rest undisposed

- Fix: let the loop run to its end, or take the elements one at a time with `pop` in a `while` loop

[Example](../compiler/vyrn-cli/tests/refusals/r90_a_break_out_of_a_loop_that_owns_must_use_elements.vyrn)

## OwedTemporary

a `{ty}` a call returns must fill a position that takes it: a `let`, a `consume` parameter or a `return`

## ReturnedCapture

`{s}` may not be returned from a closure: it is a captured binding, and the closure's result is its caller's

[Example](../compiler/vyrn-cli/tests/refusals/r28_return_a_capture_from_a_closure.vyrn)

## ReturnedToJs

`{s}` may not be returned from an exported function: it is {what}, and the JS caller releases what it is handed

[Example](../compiler/vyrn-cli/tests/refusals/r17_export_returns_a_borrow.vyrn)

## ReturnedBorrow

`{s}` may not be returned: it is {what}, and a return is owned

[Example](../compiler/vyrn-cli/tests/refusals/r39_join_of_a_borrowed_then_an_owned_match_arm.vyrn)

## TakenBorrow

{may_not}: it is {what}

[Example](../compiler/vyrn-cli/tests/check/map_key_binder_is_a_borrow.vyrn)

## TakenReceiver

`{s}` may not be moved out of its `release`: a new owner would release it again

- Fix: `match consume {s}` or `consume {s}.field` takes it apart

[Example](../compiler/vyrn-cli/tests/check/release_moves_a_record_self.vyrn)

## CopyToOwn

`{s}.copy()` if the value should own it

[Example](../compiler/vyrn-cli/tests/check/borrow_put_into_a_constructor.vyrn)

## CopyToChange

`{src}.copy()` if the change is for `{s}` alone

[Example](../compiler/vyrn-cli/tests/check/a_change_through_a_second_name_is_refused.vyrn)

## ChangePlace

change `{src}` itself if the change is meant for it

[Example](../compiler/vyrn-cli/tests/check/a_change_through_a_second_name_is_refused.vyrn)

## CopyForCaller

`{s}.copy()` if the caller needs its own value

[Example](../compiler/vyrn-cli/tests/refusals/r28_return_a_capture_from_a_closure.vyrn)

## CopyForJs

`{s}.copy()`: an `export extern fn` owns its result

[Example](../compiler/vyrn-cli/tests/refusals/r17_export_returns_a_borrow.vyrn)

## CopyFromJs

`{s}.copy()`: an `export extern fn` may not take ownership of a String its JS caller releases

## CopyForCallee

`{path}.copy()`: the callee owns its copy

[Example](../compiler/vyrn-cli/tests/check/a_consume_parameter_of_an_element_names_its_container_at_depth_1.vyrn)

## CopyBoth

`{path}.copy()` if both sides need a value

[Example](../compiler/vyrn-cli/tests/check/map_key_binder_is_a_borrow.vyrn)

## ConsumeParam

declare the parameter `{of}: consume ..` if this function should own it

[Example](../compiler/vyrn-cli/tests/refusals/r87_a_for_over_a_read_stream_parameter.vyrn)

## ConsumeNamedFn

a named function with `{of}: consume ..`, called directly, if it should own it

[Example](../compiler/vyrn-cli/tests/refusals/r50_lambda_returns_its_read_parameter.vyrn)

## ForInConsume

`for {path} in consume {of}` if the loop should take the elements

[Example](../compiler/vyrn-cli/tests/check/consume_parameter_a_loop_variable.vyrn)

## ConsumePrefix

`consume {path}` if `{root}` should give it up: the field is dead afterwards

[Example](../compiler/vyrn-cli/tests/check/consume_parameter_an_if_arm.vyrn)

## ModuleStatePassed

module state `{g}` may not be passed to a `consume` parameter via {by}: nothing may take ownership of module state (it lives for the whole module and is never dropped)

[Example](../compiler/vyrn-cli/tests/refusals/r12_module_state_to_a_consume_parameter.vyrn)

## ModuleStateConsumed

module state `{g}` may not be consumed by {by}: nothing may take ownership of module state (it lives for the whole module and is never dropped)

[Example](../compiler/vyrn-cli/tests/refusals/r29_for_in_consume_module_state.vyrn)

## ReturnedModuleState

`{s}` may not be returned: it is module state, which nothing may take, and a return is owned

- Fix: `{s}.copy()`: the caller releases what it is handed

[Example](../compiler/vyrn-cli/tests/refusals/r15_return_module_state.vyrn)

## TakenModuleState

{may_not}: it is module state, which nothing may take

- Fix: `{s}.copy()`: the callee releases what it is handed

[Example](../compiler/vyrn-cli/tests/check/consume_parameter_a_projection_of_module_state.vyrn)

## RebuiltBorrow

`{s}` is read out of `{src}` here: a place that owns it
line {here}: ... and {by} takes `{s}`, so `{s}` must be a value of its own

- Fix: `{src}.copy()` if `{s}` should own what {by} rebuilds

[Example](../compiler/vyrn-cli/tests/refusals/r26_rebuild_a_borrowed_receiver.vyrn)

## WrittenAlias

`{s}` is read out of `{src}` here: a place that owns it
line {here}: ... and {by} changes `{s}`, so `{s}` must be a value of its own

[Example](../compiler/vyrn-cli/tests/check/a_change_through_a_second_name_is_refused.vyrn)

## DroppedBorrow

`{s}` may not be dropped: it is {kind}

- Fix: `consume` the place where `{s}` is bound, so `{s}` takes the value rather than naming it
- Fix: delete the `drop`: the place that owns it releases it

[Example](../compiler/vyrn-cli/tests/refusals/r21_drop_a_borrow.vyrn)

## EscapingCapture

`{s}` may not be captured by a closure that outlives this call: it is {what}

[Example](../compiler/vyrn-cli/tests/check/a_closure_keeps_no_borrow_of_a_text_field.vyrn)

## ReleasedUnowned

{info} is released although the body does not own it

[Example](../compiler/vyrn-cli/tests/refusals/r86_a_read_parameter_does_not_release_a_must_use_value.vyrn)

## ElementTaken

`{path}` may not be taken: an element is not a place a take reaches

[Example](../compiler/vyrn-cli/tests/check/a_consume_of_an_element_names_its_container_at_depth_1.vyrn)

## SwapRemove

`{container}.swapRemove(..)` returns the element and leaves the container one shorter

[Example](../compiler/vyrn-cli/tests/check/a_consume_of_an_element_names_its_container_at_depth_1.vyrn)

## LoopTakesNothing

`consume` here has nothing to take: the loop already owns a container that is not a binding

- Fix: drop the `consume`: the elements are already owned

[Example](../compiler/vyrn-cli/tests/unlicensed/u09_for_in_consume_with_nothing_to_take.vyrn)

## ConsumeTakesNothing

`consume` here has nothing to take: the value is already owned, so there is no place to leave a hole in

- Fix: drop the `consume`: the value is already owned

[Example](../compiler/vyrn-cli/tests/refusals/r09_nothing_to_take.vyrn)

## ConsumedBorrow

`{root}` may not be consumed: it is {what}

[Example](../compiler/vyrn-cli/tests/refusals/r87_a_for_over_a_read_stream_parameter.vyrn)

## ModifyLeftEmpty

`{s}` holds no value where {at}: `consume` took it, and the caller reads the place of a `modify` parameter after the call

- Fix: store a value into `{s}` first

[Example](../compiler/vyrn-cli/tests/check/a_modify_parameter_holds_a_value_where_the_function_ends.vyrn)

## TakenApart

{what} takes apart a `{t}`, and another module declares the release of `{t}`

- Fix: take the part out through a function of the module that declares `{t}`
- Fix: move the release onto the part, so `{t}` declares none

[Example](../compiler/vyrn-cli/tests/refusals/r110_a_field_taken_out_of_a_type_another_module_releases.vyrn)

## HandedOutOfLoopArm

`{a}` may not be handed out of an arm inside a loop: the result is released on every turn, and `{a}` is bound outside the loop

- Fix: `{a}.copy()` if the arm should hand out a value of its own

## StoreRuled

cannot mutate a field of `{n}` in place (its `where` invariant could be broken mid-update); rebuild it: `{name} = {n} {{ .. }}`

[Example](../compiler/vyrn-cli/tests/refusals/r123_a_store_in_a_loop_condition.vyrn)

## StoreRefined

cannot write into `{name}` in place: a write could break the rule of `{n}`

- Fix: assign `{name}` a whole new value, which proves the rule

[Example](../compiler/vyrn-cli/tests/check/an_element_store_into_a_refinement_value_is_refused.vyrn)

## GroupRead

`{name}` is read whole while a store into its field leaves its `where` rule unchecked

- Fix: read `{name}` before the first store into its fields, or after the last

[Example](../compiler/vyrn-cli/tests/refusals/r45_a_group_record_read_whole_before_its_check.vyrn)

## GroupCall

`{f}` may read the caller's `{name}` while a store into its field leaves its `where` rule unchecked

- Fix: call `{f}` before the first store into the fields of `{name}`, or after the last

[Example](../compiler/vyrn-cli/tests/refusals/r46_a_call_while_a_callers_group_is_open.vyrn)

## GroupExit

`{what}` leaves `{name}` with its `where` rule unchecked

- Fix: finish the stores into the fields of `{name}` before the `{what}`

[Example](../compiler/vyrn-cli/tests/refusals/r47_an_exit_while_a_callers_group_is_open.vyrn)

## GroupExitWhile

the `while` condition leaves `{name}` with its `where` rule unchecked

- Fix: store into the fields of `{name}` in the loop body, not in its condition

[Example](../compiler/vyrn-cli/tests/refusals/r123_a_store_in_a_loop_condition.vyrn)

## GroupFalse

this group of stores into `{name}` ends after line {k} with `{name}.{long}` longer than `{name}.{short}`, which breaks the `where` rule of `{n}`

- Fix: store into `{name}.{short}` before any statement after line {k} that does not store into `{name}`

[Example](../compiler/vyrn-cli/tests/refusals/r49_a_group_that_ends_with_its_rule_false.vyrn)

## PayloadUnshown

the result clause of `{name}`, `{clause}`, states a value a variant of the result holds, which no build checks, and this `return` may break it: {why}

[Example](../compiler/vyrn-cli/tests/refusals/r366_a_some_the_result_clause_cannot_show.vyrn)

## ProvedKept

the {what} check stays at run time, and this module is in `proved` (vyrn.json): {why}

[Example](../compiler/vyrn-cli/tests/proved/core/bad.vyrn)

## RemoveNotMut

cannot `{op}` from `{name}` (declared without `mut`)

[Example](../compiler/vyrn-cli/tests/check/mut_a_removal_bound_by_let.vyrn)

## AssignNotMut

cannot assign to `{name}` (declared without `mut`)

[Example](../compiler/vyrn-cli/tests/check/mut_an_assign.vyrn)

## FieldNotMut

cannot mutate a field of `{name}` (declared without `mut`)

[Example](../compiler/vyrn-cli/tests/check/mut_a_field_store.vyrn)

## StoreNotMut

cannot store into `{name}` (declared without `mut`)

[Example](../compiler/vyrn-cli/tests/check/mut_an_index_store.vyrn)

## OutsideLoop

`{what}` outside a loop

[Example](../compiler/vyrn-cli/tests/check/loop_a_break.vyrn)

## DropModuleState

cannot `drop` module state `{name}`: it lives for the whole module and is reclaimed at process exit

[Example](../compiler/vyrn-cli/tests/check/drop_module_state.vyrn)

## DropUnbound

`drop` of unbound variable `{name}`

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## DropTypeParam

cannot `drop` `{name}`: its type `{t}` is a type parameter, so this body cannot know whether the instance owns heap. Release the value where its concrete type is known

[Example](../compiler/vyrn-cli/tests/check/drop_a_called_generic.vyrn)

## DropNotHeap

`drop` needs a value that owns heap (a String, an Array, a Map, or a record or union holding one) or a type declaring `impl MustUse`, but `{name}` is {t}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## KernelDefect

internal error: the kernel reached {what}; please report it

## CoreGap

internal error: the core cannot state {what}, so `{body}` is not judged

## CoreGapAt

internal error: the core cannot state {what} `{detail}`, so `{body}` is not judged

[Example](../compiler/vyrn-cli/tests/check/an_any_protocol_needs_members_that_tell_no_type.vyrn)

## FunctionFallsThrough

function `{name}` must return {owes} on all paths

[Example](../compiler/vyrn-cli/tests/check/a_result_clause_of_a_body_without_a_return.vyrn)

## LambdaFallsThrough

this lambda must return {owes} on all paths

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## LiteralMisfit

{kind} literal {v} does not fit {ty} (its range is {range})

[Example](../compiler/vyrn-cli/tests/check/literal_a_negated_literal_in_an_unsigned_slot.vyrn)

## LiteralOpenMisfit

{kind} literal {v} does not fit {ty} at every size: it must fit 8 bits, the smallest

- Fix: write `{ty}({v})`, which keeps the low bits

[Example](../compiler/vyrn-cli/tests/check/an_integer_literal_fits_every_size.vyrn)

## ShiftOutOfRange

shift amount {amt} is out of range for a {bits}-bit value (valid range is 0..{bits})

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## InvalidRegex

invalid regex `{pat}`: {err}

[Example](../compiler/vyrn-cli/tests/check/literal_a_reversed_class.vyrn)

## MatchNeedsPattern

the right side of `=~` must be a string-literal pattern

[Example](../compiler/vyrn-cli/tests/check/literal_a_literal_pattern.vyrn)

## ArrayLiteralTooLong

this array literal has {len} elements, past the limit of {limit}
  note: a literal is lowered element by element into one call frame, so its length is a compile-time cost on both backends
  note: a table this long belongs in a file the program reads, not in the program

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## AtInstance

`{call}` makes this type: give `{name}` another argument

[Example](../compiler/vyrn-cli/tests/check/a_constant_only_a_generic_body_builds_is_checked.vyrn)

## InlineTooLarge

`{name}` needs {bytes} bytes of stack for one `{ty}`, past the frame limit of {max}
  note: a value this big belongs on the heap, as an `Array<T>`

[Example](../compiler/vyrn-cli/tests/check/boundedarray_one_past_the_frame_is_rejected.vyrn)

## BoundedArrayOverflow

this literal has {len} elements but the slot is BoundedArray<_, {n}>

[Example](../compiler/vyrn-cli/tests/check/literal_a_boundedarray_slot.vyrn)

## NegNeedsNumber

unary `-` needs a numeric type, found {t}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## NotNeedsBool

unary `!` needs Bool, found {t}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## BitNotNeedsInteger

unary `~` needs an integer type, found {t}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## NoField

type {ty} has no field `{field}`

[Example](../compiler/vyrn-cli/tests/check/a_missing_field_in_the_path_is_refused_once.vyrn)

## StringLength

String has no `length`: use `byteLength` for bytes or `charCount()` for Unicode scalars

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## FieldOnNonRecord

cannot access field `{field}` on non-record type {other}

[Example](../compiler/vyrn-cli/tests/check/what_a_statement_writes_reads_as_the_writers_own.vyrn)

## FieldOnSum

cannot access field `{field}` on `{ty}`, whose value is one of its cases: `match` it, and read `{field}` in the arm of the case that holds it

[Example](../compiler/vyrn-cli/tests/check/a_field_is_read_from_a_case_of_its_sum.vyrn)

## TryConstructNotScalar

`{name}?(..)` is only for scalar refinement types and nominal scalar types

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## UnionConstruct

`{name}` is a union, which has no constructor: construct one of its members

[Example](../compiler/vyrn-cli/tests/check/a_union_has_no_constructor.vyrn)

## TryConstructArity

`{name}?` takes 1 argument, got {got}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## ConstructArity

`{name}` construction takes 1 argument, got {got}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## ConstructFrom

`{name}` is built from {base}, but the argument is {aty}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## NotRecordType

`{name}` is not a record type

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## RecordNoField

record `{name}` has no field `{field}`

[Example](../compiler/vyrn-cli/tests/check/a_missing_leaf_field_names_the_element_it_reaches.vyrn)

## FieldSetTwice

field `{field}` set twice

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## MissingField

missing field `{field}` for `{name}`

[Example](../compiler/vyrn-cli/tests/check/an_annotation_without_braces_has_no_fields.vyrn)

## CallArity

`{shown}` expects {want} argument(s), got {got}

[Example](../compiler/vyrn-cli/tests/check/call_args.vyrn)

## RecordTypeArgs

a record built from its values takes no type arguments, and `{name}` has some

- Fix: write the type where the value goes: `let x: {name}<..> = {name}(..)`

[Example](../compiler/vyrn-cli/tests/check/a_record_built_from_values_takes_no_type_arguments.vyrn)

## DefaultBeforeRequired

`{name}` has a default and `{later}` after it has none: a call leaves out its last arguments, so a parameter after one with a default has a default too

[Example](../compiler/vyrn-cli/tests/check/a_default_stands_for_the_last_arguments.vyrn)

## DefaultModify

`{name}` is a `modify` parameter, so it takes no default: the function writes through it to a place the caller names

[Example](../compiler/vyrn-cli/tests/check/a_default_stands_for_the_last_arguments.vyrn)

## NoTypeParams

`{shown}` declares no type parameters, so it takes no type arguments

[Example](../compiler/vyrn-cli/tests/check/a_method_call_writes_too_many_type_arguments.vyrn)

## ReceiverType

the receiver of `{shown}` expects {pty}, found {aty}

## SchemaOfParam

`{name}` reads the declaration of its type, and `{t}` is a type parameter; write the type itself

[Example](../compiler/vyrn-cli/tests/check/json_schema_of_a_type_parameter_is_refused.vyrn)

## AnyUncoded

`{shown}` has no JSON for {ty}: an `any {p}` may hold a value of any type with an `impl {p}`, and JSON cannot say which

- Fix: write a record of what `{p}` answers
- Fix: declare a union of the types, `type U = A | B`, whose JSON names each

[Example](../compiler/vyrn-cli/tests/check/an_any_protocol_has_no_json.vyrn)

## NotCodable

`{shown}` cannot decode into `{off}` (not a codable type)

[Example](../compiler/vyrn-cli/tests/check/the_type_to_validate_is_written.vyrn)

## NotMakeable

`{name}` cannot make a value of `{off}`: it makes numbers, `Bool`, `String`, and records, tuples, unions, `Option`, `Result`, arrays and maps of them

- Fix: write a function that calls `{name}` for each part and builds the value

[Example](../compiler/vyrn-cli/tests/check/a_value_no_test_can_make.vyrn)

## LambdaArgArity

this lambda takes {got} parameter(s), but `{callee}` argument {n} expects {want}

[Example](../compiler/vyrn-cli/tests/check/fn_slot_an_arity.vyrn)

## LambdaReturns

this lambda returns {t}, but `{callee}` expects it to return {r}

[Example](../compiler/vyrn-cli/tests/check/fn_slot_a_return_type.vyrn)

## ValueArity

{subject} is a {got}-argument function value, but `{callee}` argument {n} expects {want}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## ValueParam

{owner} expects a {a} argument, but `{callee}` will pass it {b}

[Example](../compiler/vyrn-cli/tests/check/fn_slot_a_rigid_parameter.vyrn)

## GenericFnArg

`{vn}` is generic and has a parameter that is a function, is not `read` or has a `where` clause, so it cannot be passed as a function value

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## FnArity

`{vn}` takes {got} argument(s), but `{callee}` argument {n} expects a {want}-argument function

[Example](../compiler/vyrn-cli/tests/check/a_default_stands_for_the_last_arguments.vyrn)

## NotFnArg

`{callee}` argument {n} must be a lambda `x -> ..`, a function name, or an expression of `fn` type; found {aty}

[Example](../compiler/vyrn-cli/tests/check/fn_slot_a_field.vyrn)

## LambdaReturnsSlot

this lambda returns {t}, but the expected function type `{exp}` returns {r}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## FnAritySlot

`{name}` takes {got} argument(s), but the expected function type `{exp}` takes {want}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## FnReturnsSlot

`{name}` returns {t}, but the expected function type `{exp}` returns {r}

[Example](../compiler/vyrn-cli/tests/refusals/r63_a_wider_record_a_function_value_returns.vyrn)

## BindUnit

cannot bind `{name}` to a Unit value

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## AssignMismatch

`{name}` is {to} but assigned {vty}

[Example](../compiler/vyrn-cli/tests/check/a_case_is_not_read_as_another_of_its_union.vyrn)

## ReturnMismatch

return type mismatch: expected {ret}, found {vty}

[Example](../compiler/vyrn-cli/tests/check/a_larger_union_is_no_smaller_one.vyrn)

## ForOverLanes

`for` runs its turns one after another, and {t} gives turns that may run at once

- Fix: write `parallel i in ..`

[Example](../compiler/vyrn-cli/tests/refusals/r400_a_for_over_turns_at_once.vyrn)

## ParallelNeedsLanes

`parallel` needs a type that implements `Lanes`, such as what `lanes(n)` of a device gives, found {t}

- Fix: write `for` if the turns run one after another

[Example](../compiler/vyrn-cli/tests/refusals/r401_a_parallel_loop_over_an_array.vyrn)

## ForNeedsIterable

`for` needs an Array, a String, a Map, or a type that declares `impl Iterate` (a `size` method and an `nth` projection, `fn nth(read self, ..) -> read T`), found {t}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## NotRecordNoField

`{name}` is not a record, so it has no field `{field}`

[Example](../compiler/vyrn-cli/tests/check/a_field_through_a_map_entry_is_refused_once.vyrn)

## FieldValidated

field `{field}` is {fty} (a refinement type); assign an already-constructed `{fty}` value, e.g. `{fty}(..)`

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## FieldMismatch

field `{field}` is {fty} but assigned {vty}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## MapStoreKey

`{name}` is keyed by {key}, but the key here is {k}

[Example](../compiler/vyrn-cli/tests/check/a_map_takes_a_key_of_its_key_type.vyrn)

## MapStoreValue

`{name}` holds values of type {val} but the stored value is {v}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## MapKeyChanged

`{key}` is moved into `{name}` by this store, but the value changes `{key}` first

- Fix: `{key}.copy()` as the key, so the store takes a value of its own

[Example](../compiler/vyrn-cli/tests/refusals/r51_a_map_key_the_value_changes.vyrn)

## IndexStoreNoContainer

`{name}[i] = ..` needs an Array, a Map, or a type whose impl declares the `atSet` projection (`fn atSet(modify self, ..) -> modify T`), found {other}

[Example](../compiler/vyrn-cli/tests/check/a_modify_argument_is_an_element_a_store_reaches.vyrn)

## ArrayIndexType

array index must be an Int64, found {i}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## IndexStoreKey

`{name}[..] = ..` is keyed by {key}, found {i}

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## ElementMismatch

`{name}` holds {elem} but the stored value is {v}

[Example](../compiler/vyrn-cli/tests/check/an_element_mismatch_names_the_field_it_reaches.vyrn)

## AssignUnknown

assignment to unknown variable `{name}`

[Example](../compiler/vyrn-cli/tests/check/a_linked_type_assigned_as_a_variable_is_named_as_written.vyrn)

## FieldAssignUnknown

assignment to field of unknown variable `{name}`

[Example](../compiler/vyrn-cli/tests/checker-rules.vyrn)

## IndexAssignUnknown

index-assignment to unknown variable `{name}`

[Example](../compiler/vyrn-cli/tests/check/an_unknown_root_of_a_nested_store_is_refused_once.vyrn)

## ConditionNotBool

`{word}` condition must be Bool, found {t}

[Example](../compiler/vyrn-cli/tests/check/a_run_time_body_holds_no_prop.vyrn)

## UnknownVariable

unknown variable `{name}`

[Example](../compiler/vyrn-cli/tests/check/an_imported_type_name_is_not_a_value.vyrn)

## ShrinkFixedArray

`{op}` is not available on {t}, a fixed-size array (it cannot shrink); use a growable `Array<T>`

[Example](../compiler/vyrn-cli/tests/check/shrink_pop.vyrn)

## ShrinkNeedsArray

`{op}` needs an `Array<T>`, found {t}

[Example](../compiler/vyrn-cli/tests/check/shrink_a_string.vyrn)

## DuplicateArm

duplicate `{v}` arm

[Example](../compiler/vyrn-cli/tests/check/a_byte_literal_arm_no_value_reaches_is_refused.vyrn)

## MissingVariant

`match` is missing variant `{v}`

[Example](../compiler/vyrn-cli/tests/check/match_an_option.vyrn)

## MissingLiteral

`match` is missing `{v}`

[Example](../compiler/vyrn-cli/tests/check/a_range_no_value_reaches_is_refused.vyrn)

## WildListed

`_` cannot stand for a value that can be listed: write an arm for `{v}`

[Example](../compiler/vyrn-cli/tests/check/a_record_has_one_arm.vyrn)

## MatchOpen

the values of {sty} cannot be listed, so this `match` needs an arm `{v}`

[Example](../compiler/vyrn-cli/tests/check/a_byte_literal_arm_no_value_reaches_is_refused.vyrn)
