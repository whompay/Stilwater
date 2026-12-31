// setup189: Stilwater PSP Setup. The player gives the Saints Row Xbox 360 ISO (World release, hash-checked by Disc, which
// BuildStilwaterPsp.ps1 takes from ..\stilwater\StilwaterSetup.cs); psp-pack.exe (payload)
// makes all files of the PSP port from it in a temporary folder, then they are copied to the memory stick / folder, EBOOT.PBP last.
// No network, no admin, no game files in the package.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;
[assembly: System.Reflection.AssemblyTitle("Stilwater PSP Setup")]
[assembly: System.Reflection.AssemblyProduct("Stilwater PSP")]
[assembly: System.Reflection.AssemblyVersion("0.1.0.0")]

/// DISC ///

static class PspInstall {
    const long BuildRoom = 3L << 30, OutRoom = 700L << 20;
    static string Trim(string p) { return Path.GetFullPath(p.Trim('"', ' ')).TrimEnd(Path.DirectorySeparatorChar); }
    /// A memory stick, PPSSPP's own memory stick folder, or null.
    public static string Detect() {
        foreach (var d in DriveInfo.GetDrives()) try { if (d.DriveType == DriveType.Removable && d.IsReady && Directory.Exists(Path.Combine(d.Name, "PSP"))) return Path.Combine(d.Name, "PSP", "GAME", "StilwaterPSP"); } catch { }
        string pp = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments), "PPSSPP", "PSP");
        return Directory.Exists(pp) ? Path.Combine(pp, "GAME", "StilwaterPSP") : null;
    }
    /// What Browse… picked -> the game folder: a stick (or anything with a PSP folder) gets PSP\GAME\StilwaterPSP.
    public static string Target(string picked) {
        if (Path.GetFileName(picked).Equals("StilwaterPSP", StringComparison.OrdinalIgnoreCase)) return picked;
        if (Directory.Exists(Path.Combine(picked, "PSP"))) return Path.Combine(picked, "PSP", "GAME", "StilwaterPSP");
        if (Path.GetFileName(picked).Equals("PSP", StringComparison.OrdinalIgnoreCase)) return Path.Combine(picked, "GAME", "StilwaterPSP");
        try { if (new DriveInfo(picked).DriveType == DriveType.Removable && Path.GetPathRoot(picked) == picked) return Path.Combine(picked, "PSP", "GAME", "StilwaterPSP"); } catch { }
        return Path.Combine(picked, "StilwaterPSP");
    }
    /// null = new, "update" = an older Stilwater PSP, else why not
    public static string Existing(string dest) {
        if (File.Exists(dest)) return "That is a file. Choose a folder.";
        if (!Directory.Exists(dest) || Directory.GetFileSystemEntries(dest).Length == 0) return null;
        return File.Exists(Path.Combine(dest, "stilwater.pak")) || File.Exists(Path.Combine(dest, "setup-not-finished.txt")) ? "update" : "That folder already has other files in it. Choose a new folder.";
    }
    static long Free(string path) { try { return new DriveInfo(Path.GetPathRoot(path)).AvailableFreeSpace; } catch { return long.MaxValue; } }

    /// linkFrom: tests only (see Disc.Extract).
    public static string Run(string iso, string destination, string linkFrom, Action<int,string> progress, CancellationToken cancel, string workRoot = null) {
        destination = Trim(destination);
        if (Path.GetDirectoryName(destination) == null) throw new IOException("Choose a folder, not a whole drive.");
        string ex = Existing(destination); if (ex != null && ex != "update") throw new IOException(ex);
        long old = 0; if (ex == "update") foreach (string f in Directory.GetFiles(destination, "*", SearchOption.AllDirectories)) old += new FileInfo(f).Length;
        if (Free(destination) + old < OutRoom) throw new IOException("There is not enough free space for the game (" + (OutRoom >> 20) + " MB needed at " + Path.GetPathRoot(destination) + ").");
        progress(0, "Checking your disc…");
        using (var disc = new Disc(iso.Trim('"', ' '))) {
            var packs = disc.Packfiles();
            var videos = disc.Files.FindAll(e => { foreach (string v in new[] { "videos/logo_thq_hd.bik", "videos/logo_volition_hd.bik", "videos/sr_nite_01.bik" }) if (e.Name.Equals(v, StringComparison.OrdinalIgnoreCase)) return true; return false; });
            if (videos.Count != 3) throw new IOException("This disc has no menu videos.");
            long needed = BuildRoom; if (linkFrom == null) foreach (var e in packs) needed += e.Size;
            // the PC does the work; the memory stick only gets the result
            string root = workRoot ?? Path.GetTempPath();
            if (workRoot == null && Free(root) < needed) {
                foreach (var d in DriveInfo.GetDrives()) try { if (d.DriveType == DriveType.Fixed && d.IsReady && d.AvailableFreeSpace >= needed) { root = d.Name; break; } } catch { }
                if (Free(root) < needed) throw new IOException("Setup needs " + ((needed >> 30) + 1) + " GB of free space on your PC while it works. It is freed again afterwards.");
            }
            string work = Path.Combine(root, "stilwater-psp-setup-" + Guid.NewGuid().ToString("N").Substring(0, 8));
            Directory.CreateDirectory(work);
            string log = Path.Combine(work, "log.txt");
            try {
                string pf = Path.Combine(work, "packfiles"), vf = Path.Combine(work, "videos"), outDir = Path.Combine(work, "out");
                string report = disc.Extract(packs, pf, linkFrom, 1, (n, s) => progress(n * 15 / 95, "Reading the game files from your disc…"), cancel);
                disc.Extract(videos, vf, null, 0, (n, s) => { }, cancel);
                using (Stream payload = Assembly.GetExecutingAssembly().GetManifestResourceStream("payload.zip"))
                using (var archive = new ZipArchive(payload, ZipArchiveMode.Read)) foreach (var entry in archive.Entries) if (entry.Name.Length != 0) entry.ExtractToFile(Path.Combine(work, entry.Name), false);
                var clock = Stopwatch.StartNew();
                Build(Path.Combine(work, "psp-pack.exe"), pf, outDir, vf, log, progress, cancel);
                report += String.Format("; built in {0:0} s", clock.Elapsed.TotalSeconds);
                foreach (string f in new[] { "Read me.txt", "Third-party notices.txt" }) File.Move(Path.Combine(work, f), Path.Combine(outDir, f));
                long bytes = Copy(outDir, Path.Combine(work, "EBOOT.PBP"), destination, progress, cancel);
                progress(100, "Ready to play.");
                return report + String.Format("; {0} bytes installed", bytes);
            } finally {
                for (int t = 0; Directory.Exists(work); t++) { try { Directory.Delete(work, true); } catch (Exception) { if (t >= 20) break; Thread.Sleep(500); } }
            }
        }
    }

    static void Build(string exe, string packs, string outDir, string videos, string log, Action<int,string> progress, CancellationToken cancel) {
        var tail = new Queue<string>(); string failed = null; bool ok = false;
        // short plain names inside the work folder: no trouble with spaces or letters in the user's folder names
        var info = new ProcessStartInfo(exe, "packfiles setup out videos") { WorkingDirectory = Path.GetDirectoryName(exe), UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true, StandardOutputEncoding = Encoding.UTF8, StandardErrorEncoding = Encoding.UTF8 };
        using (var p = new Process { StartInfo = info })
        using (var w = new StreamWriter(log)) {
            DataReceivedEventHandler on = (s, e) => {
                if (e.Data == null) return;
                lock (tail) {
                    w.WriteLine(e.Data);
                    if (e.Data.StartsWith("PROGRESS ")) { string[] a = e.Data.Split(new[] { ' ' }, 3); int n; if (Int32.TryParse(a[1], out n)) progress(15 + Math.Min(n, 100) * 75 / 100, a[2] + "…"); return; }
                    if (e.Data == "READY") ok = true;
                    if (e.Data.StartsWith("FAILED ")) failed = e.Data.Substring(7);
                    tail.Enqueue(e.Data); if (tail.Count > 14) tail.Dequeue();
                }
            };
            p.OutputDataReceived += on; p.ErrorDataReceived += on;
            p.Start(); try { p.PriorityClass = ProcessPriorityClass.BelowNormal; } catch { }
            p.BeginOutputReadLine(); p.BeginErrorReadLine();
            while (!p.WaitForExit(250)) if (cancel.IsCancellationRequested) {
                try { using (var k = Process.Start(new ProcessStartInfo("taskkill.exe", "/T /F /PID " + p.Id) { UseShellExecute = false, CreateNoWindow = true })) k.WaitForExit(10000); } catch { }
                p.WaitForExit(10000); cancel.ThrowIfCancellationRequested();
            }
            p.WaitForExit();
            if (p.ExitCode == 0 && ok) return;
        }
        string keep = Path.Combine(Path.GetTempPath(), "Stilwater PSP Setup log.txt");
        try { File.Copy(log, keep, true); } catch { }
        throw new IOException("Setup could not make the PSP files" + (failed == null ? "" : " (step \"" + failed + "\")") + ". If other programs are open, close them and try again.\r\n\r\nDetails: " + keep);
    }

    static long Copy(string from, string eboot, string to, Action<int,string> progress, CancellationToken cancel) {
        var files = new List<string>(Directory.GetFiles(from, "*", SearchOption.AllDirectories)); files.Sort(StringComparer.OrdinalIgnoreCase);
        long total = 0, done = 0; foreach (string f in files) total += new FileInfo(f).Length; total += new FileInfo(eboot).Length;
        Directory.CreateDirectory(to);
        string mark = Path.Combine(to, "setup-not-finished.txt"), target = Path.Combine(to, "EBOOT.PBP");
        File.WriteAllText(mark, "Stilwater PSP Setup did not finish. Run it again and choose this folder.\r\n");
        if (File.Exists(target)) File.Delete(target); // not in the PSP's menu until everything is there
        files.Add(eboot);
        var buffer = new byte[1 << 20];
        foreach (string f in files) {
            string path = f == eboot ? target : Path.Combine(to, f.Substring(from.Length + 1));
            Directory.CreateDirectory(Path.GetDirectoryName(path));
            byte[] a, b;
            using (var sha = SHA256.Create()) using (var i = File.OpenRead(f)) using (var o = new FileStream(path, FileMode.Create, FileAccess.Write)) {
                int n; while ((n = i.Read(buffer, 0, buffer.Length)) > 0) { cancel.ThrowIfCancellationRequested(); o.Write(buffer, 0, n); sha.TransformBlock(buffer, 0, n, null, 0); done += n; progress(90 + (int)(done * 10 / total), "Copying the game…"); }
                sha.TransformFinalBlock(buffer, 0, 0); a = sha.Hash; o.Flush(true);
            }
            using (var sha = SHA256.Create()) using (var i = File.OpenRead(path)) b = sha.ComputeHash(i);
            if (BitConverter.ToString(a) != BitConverter.ToString(b)) throw new IOException("A file did not copy correctly: " + path + "\r\nThe memory stick may be faulty.");
        }
        File.Delete(mark);
        return total;
    }
}

sealed class PspForm : Form {
    readonly TextBox iso = new TextBox(), folder = new TextBox(), donePath = new TextBox();
    readonly Button browseIso = new Button(), browseFolder = new Button(), install = new Button(), cancel = new Button(), openFolder = new Button();
    readonly Label status = new Label(), doneTitle = new Label(), doneText = new Label(), where = new Label(); readonly ProgressBar progress = new ProgressBar();
    readonly List<Control> page1 = new List<Control>();
    CancellationTokenSource cancellation; bool busy, ready; string isoChecked, isoError;
    public PspForm() {
        Text = "Stilwater PSP 0.1 Setup"; ClientSize = new Size(600, 400); Font = new Font("Segoe UI", 10);
        FormBorderStyle = FormBorderStyle.FixedDialog; MaximizeBox = false; StartPosition = FormStartPosition.CenterScreen; BackColor = Color.FromArgb(248,248,250);
        Controls.Add(new Label { Text = "Stilwater PSP", Font = new Font("Segoe UI", 24, FontStyle.Bold), Bounds = new Rectangle(28,22,540,48) });
        page1.Add(new Label { Text = "Makes the PSP game from your own Saints Row disc. This takes several minutes.", Bounds = new Rectangle(30,77,560,28) });
        page1.Add(new Label { Text = "Saints Row (Xbox 360) disc image (.iso)", Bounds = new Rectangle(30,115,520,23) });
        iso.SetBounds(30,141,440,28); browseIso.Text = "Browse…"; browseIso.SetBounds(480,139,90,30);
        page1.Add(new Label { Text = "Install to (your PSP's memory stick, or a folder for PPSSPP)", Bounds = new Rectangle(30,184,540,23) });
        folder.SetBounds(30,210,440,28); browseFolder.Text = "Browse…"; browseFolder.SetBounds(480,208,90,30);
        folder.Text = PspInstall.Detect() ?? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), "StilwaterPSP");
        status.SetBounds(30,256,540,66); progress.SetBounds(30,328,540,8);
        page1.AddRange(new Control[] { iso, browseIso, folder, browseFolder, status, progress });
        install.Text = "Install"; install.SetBounds(450,350,120,36); cancel.Text = "Close"; cancel.SetBounds(320,350,120,36);
        doneTitle.Text = "Stilwater PSP is ready"; doneTitle.Font = new Font("Segoe UI", 14, FontStyle.Bold); doneTitle.SetBounds(30,82,540,32);
        where.Text = "Installed to:"; where.SetBounds(30,122,540,23); donePath.ReadOnly = true; donePath.SetBounds(30,148,440,28);
        openFolder.Text = "Open folder"; openFolder.SetBounds(480,146,90,30); doneText.SetBounds(30,190,540,150);
        doneText.Text = "On a PSP: open Game > Memory Stick and start Stilwater PSP. The PSP needs custom firmware.\r\n\r\nIn PPSSPP: open EBOOT.PBP in this folder.\r\n\r\nTo remove the game, delete this folder.";
        foreach (var c in page1) Controls.Add(c);
        foreach (var c in new Control[] { doneTitle, where, donePath, openFolder, doneText }) { c.Visible = false; Controls.Add(c); }
        Controls.Add(install); Controls.Add(cancel);
        iso.TextChanged += delegate { Check(); }; folder.TextChanged += delegate { Check(); }; Check();
        browseIso.Click += delegate { using (var d = new OpenFileDialog { Filter = "Xbox 360 disc image|*.iso", CheckFileExists = true }) if (d.ShowDialog() == DialogResult.OK) iso.Text = d.FileName; };
        browseFolder.Click += delegate { using (var d = new FolderBrowserDialog { Description = "Choose your PSP's memory stick, or a folder on your PC" }) if (d.ShowDialog() == DialogResult.OK) folder.Text = PspInstall.Target(d.SelectedPath); };
        openFolder.Click += delegate { try { Process.Start("explorer.exe", "\"" + donePath.Text + "\""); } catch { } };
        cancel.Click += delegate { if (busy) { cancellation.Cancel(); status.Text = "Cancelling…"; } else Close(); };
        FormClosing += delegate(object s, FormClosingEventArgs e) { if (busy) { cancellation.Cancel(); status.Text = "Cancelling…"; e.Cancel = true; } };
        install.Click += async delegate {
            if (ready) { Close(); return; }
            string source = iso.Text, target = folder.Text.Trim('"', ' ');
            if (PspInstall.Existing(target) == "update" && MessageBox.Show(this, "Stilwater PSP is already in this folder:\n" + target + "\n\nReplace it? Your saved games are kept.", Text, MessageBoxButtons.OKCancel, MessageBoxIcon.Question) != DialogResult.OK) return;
            busy = true; cancellation = new CancellationTokenSource(); Lock(false); cancel.Text = "Cancel"; status.ForeColor = ForeColor;
            var reporter = new Progress<Tuple<int,string>>(p => { if (!busy || cancellation.IsCancellationRequested) return; progress.Value = p.Item1; status.Text = p.Item2; });
            string end = null;
            try {
                await Task.Run(() => PspInstall.Run(source, target, null, (n, s) => ((IProgress<Tuple<int,string>>)reporter).Report(Tuple.Create(n, s)), cancellation.Token));
                ready = true; ShowFinal(Path.GetFullPath(target));
            } catch (OperationCanceledException) { end = "Setup was cancelled."; }
            catch (Exception e) { end = "Setup could not finish."; MessageBox.Show(this, e.Message, Text, MessageBoxButtons.OK, MessageBoxIcon.Error); }
            busy = false; cancellation.Dispose(); cancel.Text = "Close"; Lock(true);
            if (!ready) { Check(); progress.Value = 0; status.Text = end; }
        };
    }
    void Lock(bool on) { install.Enabled = iso.Enabled = folder.Enabled = browseIso.Enabled = browseFolder.Enabled = on; }
    void Check() {
        if (busy || ready) return;
        string p = iso.Text.Trim('"', ' '), f = folder.Text.Trim('"', ' '), why = null;
        if (p.Length == 0) why = "Choose your Saints Row disc image. It is only read, never changed.";
        else if (!File.Exists(p)) why = "Disc image not found: " + p;
        else {
            if (isoChecked != p) { isoChecked = p; try { using (new Disc(p)) { } isoError = null; } catch (Exception e) { isoError = e.Message; } }
            why = isoError;
        }
        bool update = false;
        if (why == null) try { if (f.Length == 0) why = "Choose where to install."; else { string ex = PspInstall.Existing(Path.GetFullPath(f)); update = ex == "update"; if (!update) why = ex; } } catch (Exception) { why = "That folder name can't be used."; }
        install.Enabled = why == null; status.ForeColor = why == null ? Color.DarkGreen : p.Length == 0 ? ForeColor : Color.Firebrick;
        status.Text = why ?? (update ? "Ready to update. Your saved games are kept." : "Your disc is OK. Ready to install.");
    }
    public void Fill(string i, string f) { iso.Text = i; if (f != null) folder.Text = f; Check(); }
    public void ShowFinal(string path) {
        foreach (var c in page1) c.Visible = false;
        foreach (var c in new Control[] { doneTitle, where, donePath, openFolder, doneText }) c.Visible = true;
        donePath.Text = path; install.Text = "Finish"; cancel.Visible = false;
    }
    /// Tests: --install <iso> <folder> <result.txt> [<packfiles folder to hard-link from> [<work root>]]; --preview <png> [<iso> <folder> | final]
    [STAThread] static int Main(string[] a) {
        if (a.Length >= 4 && a[0] == "--install") {
            try { var said = new List<string>(); string r = PspInstall.Run(a[1], a[2], a.Length > 4 ? a[4] : null, (n, s) => { lock (said) if (said.Count == 0 || !said[said.Count - 1].EndsWith(s)) said.Add(n + " " + s); }, CancellationToken.None, a.Length > 5 ? a[5] : null); File.WriteAllText(a[3], "OK " + r + "\r\n" + String.Join("\r\n", said)); return 0; }
            catch (Exception e) { File.WriteAllText(a[3], e.ToString()); return 1; }
        }
        Application.EnableVisualStyles(); Application.SetCompatibleTextRenderingDefault(false);
        if (a.Length >= 2 && a[0] == "--preview") {
            using (var f = new PspForm()) { if (a.Length == 4) f.Fill(a[2], a[3]); else if (a.Length == 3) f.ShowFinal(@"E:\PSP\GAME\StilwaterPSP"); f.StartPosition = FormStartPosition.Manual; f.Location = new Point(-30000, -30000); f.ShowInTaskbar = false; f.Show(); Application.DoEvents(); using (var b = new Bitmap(f.Width, f.Height)) { f.DrawToBitmap(b, new Rectangle(0, 0, f.Width, f.Height)); b.Save(a[1]); } }
            return 0;
        }
        Application.Run(new PspForm()); return 0;
    }
}
