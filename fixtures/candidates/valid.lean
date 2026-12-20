import TrustedProject.Basic

theorem candidate_no_axioms : True := by
  trivial

theorem candidate_classical (p : Prop) : p ∨ ¬p := by
  exact Classical.em p
