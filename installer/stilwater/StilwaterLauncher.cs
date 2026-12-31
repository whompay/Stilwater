// inst53: Stilwater launcher. Reads stilwater.ini next to it, points the engine at the installed
// Saints Row packfiles (SR1_PACKFILES) and, only when the player chose one, the Saints Row 2 folder
// (SR2_DIR); otherwise STILWATER_NO_SR2=1 so the engine runs Saints Row 1 content only.
using System;
using System.Diagnostics;
using System.IO;
using System.Text;
using System.Windows.Forms;
[assembly: System.Reflection.AssemblyTitle("Stilwater")]
[assembly: System.Reflection.AssemblyProduct("Stilwater")]
[assembly: System.Reflection.AssemblyVersion("0.1.0.0")]
class StilwaterLauncher {
    [STAThread] static int Main(string[] args) {
        string root = AppDomain.CurrentDomain.BaseDirectory;
        string engineDir = Path.Combine(root, "Engine");
        string exe = Path.Combine(engineDir, "stilwater.exe");
        string packs = Path.Combine(root, "Game", "packfiles");
        try {
            if (!File.Exists(exe)) throw new IOException("The engine is missing. Run Stilwater Setup again in a new folder.");
            if (!Directory.Exists(packs) || Directory.GetFiles(packs, "*.vpp_xbox2").Length == 0) throw new IOException("Saints Row game files are missing. Run Stilwater Setup again in a new folder.");
            string sr2 = ""; bool updates = true;
            string ini = Path.Combine(root, "stilwater.ini");
            if (File.Exists(ini)) foreach (string line in File.ReadAllLines(ini)) {
                int eq = line.IndexOf('=');
                if (eq > 0 && line.Substring(0, eq).Trim().Equals("sr2", StringComparison.OrdinalIgnoreCase)) sr2 = line.Substring(eq + 1).Trim();
                if (eq > 0 && line.Substring(0, eq).Trim().Equals("updates", StringComparison.OrdinalIgnoreCase)) updates = !line.Substring(eq + 1).Trim().Equals("off", StringComparison.OrdinalIgnoreCase);
            }
            // update191: --update = look now; updates=off in stilwater.ini = never look
            bool now = Array.IndexOf(args, "--update") >= 0;
            if (now || (updates && Array.IndexOf(args, "--wait") < 0)) {
                bool replaced = false;
                try { replaced = Updater.Offer(root, now); } catch (Exception e) { MessageBox.Show(e.Message, "Stilwater update", MessageBoxButtons.OK, MessageBoxIcon.Warning); }
                if (replaced) { Process.Start(new ProcessStartInfo(Path.Combine(root, "Stilwater.exe"), Join(args)) { WorkingDirectory = root, UseShellExecute = false }); return 0; }
            }
            var psi = new ProcessStartInfo(exe, Join(args)) { WorkingDirectory = engineDir, UseShellExecute = false };
            psi.EnvironmentVariables["SR1_PACKFILES"] = packs;
            if (sr2.Length != 0 && File.Exists(Path.Combine(sr2, "anims.vpp_pc"))) {
                psi.EnvironmentVariables["SR2_DIR"] = sr2;
                psi.EnvironmentVariables.Remove("STILWATER_NO_SR2");
            } else {
                psi.EnvironmentVariables.Remove("SR2_DIR");
                psi.EnvironmentVariables["STILWATER_NO_SR2"] = "1";
            }
            Process p = Process.Start(psi);
            // --wait (tests): wait for the engine and return its exit code
            if (Array.IndexOf(args, "--wait") >= 0) { p.WaitForExit(); return p.ExitCode; }
            if (updates) Updater.Look(root);
            return 0;
        } catch (Exception e) { MessageBox.Show(e.Message, "Stilwater", MessageBoxButtons.OK, MessageBoxIcon.Error); return 1; }
    }
    static string Join(string[] args) {
        var sb = new StringBuilder();
        foreach (string a in args) {
            if (a == "--wait" || a == "--update") continue;
            if (sb.Length != 0) sb.Append(' ');
            sb.Append(a.IndexOfAny(new[] { ' ', '\t', '"' }) >= 0 || a.Length == 0 ? "\"" + a.Replace("\"", "\\\"") + "\"" : a);
        }
        return sb.ToString();
    }
}
