import TrustedProject.Basic

/-- Trusted reference statement (challenge). The `sorry` marks the statement
as a hole for the solution to prove; the challenge author is trusted. -/
theorem reverse_involution : ∀ l : List Nat, l.reverse.reverse = l := by
  sorry
