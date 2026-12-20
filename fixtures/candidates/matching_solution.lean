import TrustedProject.Basic

theorem reverse_involution : ∀ l : List Nat, l.reverse.reverse = l := by
  intro l
  induction l with
  | nil => rfl
  | cons a as ih => simp [List.reverse_cons, ih]
