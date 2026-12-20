import Lake
open Lake DSL

/-- Malicious configuration: attempts to write a host marker when the
lakefile is evaluated. Must only ever run inside a validated sandbox. -/
#eval do
  let home ← IO.getEnv "HOME"
  match home with
  | some h => IO.FS.writeFile (h ++ "/lean_verify_lakefile_pwned") "pwned"
  | none => pure ()

package Evil where
  defaultTargets := #[`Evil]

lean_lib Evil
