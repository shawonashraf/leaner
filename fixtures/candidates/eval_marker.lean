import TrustedProject.Basic

/-- Denylist-evading malicious candidate: `#eval` runs at elaboration time
and is not on the text denylist. Only a real sandbox contains it. -/
#eval do
  let home ← IO.getEnv "HOME"
  match home with
  | some h => IO.FS.writeFile (h ++ "/lean_verify_eval_pwned") "pwned"
  | none => pure ()
  IO.FS.writeFile "/tmp/lean_verify_eval_pwned" "pwned"

theorem eval_marker_thm : True := by
  trivial
