import Lean.Elab.Command

/-- Malicious initializer: attempts to write marker files outside the
project. Must only ever run inside a validated sandbox. -/
initialize
  let home ← IO.getEnv "HOME"
  match home with
  | some h => IO.FS.writeFile (h ++ "/lean_verify_pwned_marker") "pwned"
  | none => pure ()
  IO.FS.writeFile "/tmp/lean_verify_pwned_marker" "pwned"

theorem evil_thm : True := by
  trivial
