# Example: verifying a PyTorch 2-layer MLP workload

This example demonstrates the PLAN.md rule 8 boundary on a realistic
workload: **tooling parses the PyTorch model statically and builds a
conservative shape model as data; Lean checks the generated shape
propositions.** Unsupported or unknown cases are refused, never labeled
verified.

Everything below was executed on the development machine; the outputs are
real captures.

## The workload

[`examples/pytorch_mlp/mlp.py`](../examples/pytorch_mlp/mlp.py) — a
standard MNIST-style MLP:

```python
class MLP(nn.Module):
    def __init__(self):
        super().__init__()
        self.layer1 = nn.Linear(784, 128)
        self.layer2 = nn.Linear(128, 10)

    def forward(self, x):
        x = torch.relu(self.layer1(x))
        return self.layer2(x)
```

Expected behavior: a batch of flattened 28×28 images `[B, 784]` produces
logits `[B, 10]` for every batch size `B`.

## Step 1 — static shape extraction (never executes the Python)

```text
$ python3 examples/pytorch_mlp/extract_shapes.py
{
  "source": "mlp.py (parsed statically, never executed)",
  "layers": [[784, 128], [128, 10]],
  "input_width": 784,
  "output_width": 10,
  "activations": "relu (shape-preserving)",
  "supported": true
}
```

The extractor (`extract_shapes.py`) parses the AST only — it never
imports or runs the workload, so a malicious `mlp.py` cannot execute code
during extraction. It supports exactly one subset: `nn.Linear` layers
assigned in `__init__` plus a forward that is a pure chain of those layers
with optional shape-preserving activations. Anything else is refused:

```text
$ python3 examples/pytorch_mlp/extract_shapes.py --mlp /tmp/conv.py --out-dir /tmp/out
unsupported: unsupported layer type in __init__: ... attr='Conv2d' ...
exit 3            # no files generated
```

It emits three artifacts:

- `shape_model.json` — the extracted model as data (above)
- `candidate.lean` — shape propositions, proved by `rfl`:

```lean
import MlpExample.Shape

theorem layer1_shape (B : Nat) : linearShape 784 128 [B, 784] = some [B, 128] := by
  rfl
theorem layer2_shape (B : Nat) : linearShape 128 10 [B, 128] = some [B, 10] := by
  rfl
theorem mlp_end_to_end (B : Nat) :
    mlpShape [(784, 128), (128, 10)] [B, 784] = some [B, 10] := by
  rfl
theorem incompatible_input_rejected (B : Nat) :
    mlpShape [(784, 128), (128, 10)] [B, 785] = none := by
  rfl
```

- `reference.lean` — the same statements with `sorry` (the trusted
  challenge for the comparator flow)

The shape IR lives in the example project
([`project/MlpExample/Shape.lean`](../examples/pytorch_mlp/project/MlpExample/Shape.lean)):
`linearShape` maps an input shape through one linear layer (preserving
leading dimensions like the batch, returning `none` on width mismatch),
and `mlpShape` folds a stack of layers, propagating `none`. Note the
last theorem: the model **rejects** an incompatible input width (785)
rather than guessing — conservative failure, never a silent pass. All
theorems are universally quantified over the batch dimension `B`.

## Step 2 — formal verification (Lean is the judge)

```text
$ leaner formalize-and-check --project examples/pytorch_mlp/project \
    --spec examples/pytorch_mlp/spec.txt \
    --candidate examples/pytorch_mlp/candidate.lean --trust trusted --json
exit 0
```

```text
status=formally_verified | verified_scope=formal_only | semantic_alignment=not_checked
axiom_audit: passed
  LeanVerifyCandidate.layer1_shape               -> [propext, Classical.choice]
  LeanVerifyCandidate.layer2_shape               -> [propext, Classical.choice]
  LeanVerifyCandidate.mlp_end_to_end             -> [propext, Classical.choice]
  LeanVerifyCandidate.incompatible_input_rejected -> [propext, Classical.choice]
```

Lean's kernel checked all four propositions; the axiom audit shows every
theorem depends only on the two standard axioms in use (both allowed by
the strict policy). `semantic_alignment=not_checked`: formal success alone
never claims the natural-language spec was captured.

## Step 3 — semantic alignment against a trusted reference

```text
$ leaner formalize-and-check --project examples/pytorch_mlp/project \
    --spec examples/pytorch_mlp/spec.txt \
    --candidate examples/pytorch_mlp/candidate.lean \
    --reference examples/pytorch_mlp/reference.lean --trust trusted --json
exit 0
```

```text
status=verified | verified_scope=reference_equivalence
  | verification_level=semantically_aligned | semantic_alignment=approved_by_reference
comparator: accepted | sandboxed: true
theorems: [layer1_shape, layer2_shape, mlp_end_to_end, incompatible_input_rejected]
```

`lake comparator` established that each candidate theorem proves the
*same statement* as the trusted reference, with the candidate build inside
its bwrap sandbox. Caveat (from the comparator docs): this proves
equivalence to the reference *as written down* — the reference author is
trusted to have captured the intended meaning.

## Step 4 — negative control: a tampered candidate is rejected

Replacing `mlp_end_to_end` with a **true but different** statement
(layer-1 shape only) yields a candidate that compiles and passes the axiom
audit — and is still rejected:

```text
status=failed | verification_level=formally_verified
  | semantic_alignment=rejected_by_reference
checks: lean_acceptance=passed, axiom_audit=passed
reason: ... compare_statements: Challenge and solution theorem statement
  do not match: 'mlp_end_to_end'
exit 1
```

The formal layer passed (`verification_level=formally_verified`,
`lean_acceptance=passed`) but the meaning was rejected — compilation is
not semantic alignment, made observable.

## Reproducibility

`tests/example_tests.rs` runs this whole example end-to-end in CI (it
skips cleanly when `python3`, `lake`, or a working `bwrap` is
unavailable): extract → formal check → reference check, asserting
`formally_verified` then `verified`.

Note: PyTorch itself is not required for this example — the extraction is
static by design. Cross-checking the shape model against a live PyTorch
run would be *behavioral* evidence (a separate report level), and was not
performed here (torch is not installed on the development machine).
