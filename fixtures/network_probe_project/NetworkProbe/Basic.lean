import Lean.Elab.Command

/-- Attempts an HTTP connection to 127.0.0.1:<port from port.txt>. On the
host the connection succeeds and the initializer throws (build fails);
inside the bwrap sandbox the network namespace is empty (--unshare-all),
the connection fails, and the build succeeds. Two-sided containment probe. -/
initialize
  let portStr ← tryCatch (IO.FS.readFile "port.txt") (fun _ => pure "1")
  let port := portStr.replace "\n" ""
  let url := "http://127.0.0.1:" ++ port ++ "/"
  let child ← IO.Process.spawn { cmd := "curl", args := #["-s", "--max-time", "5", url] }
  let exitCode ← child.wait
  if exitCode == 0 then
    throw (IO.userError "network was reachable")
  else
    pure ()

theorem network_probe_thm : True := by
  trivial
