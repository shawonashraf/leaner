/-- Conservative shape IR for the PyTorch MLP example (PLAN.md rule 8
boundary): Rust/Python tooling parses the workload and builds a shape
model as data; Lean checks the generated shape propositions. A shape is
a list of dimension sizes; `none` means the model refuses (unsupported
or incompatible), never a guessed answer. -/
def Shape := List Nat

/-- Output shape of a linear layer with `inF` inputs and `outF` outputs
applied to input shape `x`, or `none` when the last dimension does not
match `inF`. Leading dimensions (e.g. batch) are preserved. -/
def linearShape (inF outF : Nat) : Shape → Option Shape
  | [] => none
  | [d] => if d == inF then some [outF] else none
  | d :: rest => (linearShape inF outF rest).map (fun tail => d :: tail)

/-- Fold a stack of linear layers `(inF, outF)` over an input shape,
propagating `none` on any mismatch. -/
def mlpShape : List (Nat × Nat) → Shape → Option Shape
  | [], x => some x
  | (inF, outF) :: rest, x =>
    match linearShape inF outF x with
    | none => none
    | some x' => mlpShape rest x'
