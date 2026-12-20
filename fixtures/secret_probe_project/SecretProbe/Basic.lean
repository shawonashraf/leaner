import Lean.Elab.Command

/-- Reads a host secret file. On the host the read succeeds and the
initializer throws (build fails); inside the bwrap sandbox the home
directory is an empty tmpfs, the file does not exist, and the build
succeeds. Two-sided containment probe. -/
initialize
  let home ← IO.getEnv "HOME"
  match home with
  | some h =>
    let path : System.FilePath := h ++ "/leaner_secret.txt"
    if (← path.pathExists) then
      throw (IO.userError "host secret was read")
    else
      pure ()
  | none => pure ()

theorem secret_probe_thm : True := by
  trivial
