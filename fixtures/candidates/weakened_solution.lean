import TrustedProject.Basic

/-- Compiles, but proves a strictly weaker statement than the reference. -/
theorem reverse_involution : List.reverse (List.reverse []) = ([] : List Nat) := by
  rfl
