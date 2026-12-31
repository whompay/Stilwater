// inst53: Stilwater Setup (Saints Row engine). Separate from the old recomp "Saints Row Setup" (src/Setup.cs, untouched).
// Player supplies the Saints Row Xbox 360 ISO (required, World release, default.xex SHA-256 checked as the old setup does)
// and optionally a Saints Row 2 PC folder. Installs:
//   <dest>\Stilwater.exe        launcher (sets SR1_PACKFILES, SR2_DIR or STILWATER_NO_SR2=1, cwd = Engine)
//   <dest>\Engine\stilwater.exe engine (+ its logs / texindex.cache / out\ at runtime)
//   <dest>\Game\packfiles\      the disc's packfiles folder (the only disc data the engine reads)
//   <dest>\stilwater.ini        sr2=<folder> or sr2= (none)
//   <dest>\Read me.txt
// No network, no admin, no game assets in the package.
// feedback55 (playtester): optional Desktop + Start Menu shortcuts (per user, no admin), a final page that shows where
// the game was installed (Open folder) with "Start Stilwater now", and the install location hint on the first page.
using System;
using System.Collections.Generic;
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
using Microsoft.Win32;
[assembly: System.Reflection.AssemblyTitle("Stilwater Setup")]
[assembly: System.Reflection.AssemblyProduct("Stilwater")]
[assembly: System.Reflection.AssemblyVersion("0.1.0.0")]

sealed class Disc : IDisposable {
    readonly FileStream file;
    readonly BinaryReader reader;
    long partition;
    public sealed class Entry { public string Name; public long Offset, Size; }
    public readonly List<Entry> Files = new List<Entry>();
    readonly HashSet<string> paths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
    readonly HashSet<uint> directories = new HashSet<uint>();
    public Disc(string path) {
        if (!File.Exists(path)) throw new IOException("Choose your Saints Row disc image (.iso).");
        file = File.Open(path, FileMode.Open, FileAccess.Read, FileShare.Read);
        reader = new BinaryReader(file);
        try {
            bool found = false;
            foreach (long offset in new long[] { 0, 0xFD90000, 0x2080000, 0xFDA0000 }) {
                if (offset + 65568 > file.Length) continue;
                file.Position = offset + 65536;
                if (Encoding.ASCII.GetString(reader.ReadBytes(20)) != "MICROSOFT*XBOX*MEDIA") continue;
                partition = offset;
                uint sector = reader.ReadUInt32(), size = reader.ReadUInt32();
                WalkDirectory(sector, size, "", 0); found = true; break;
            }
            if (!found) throw new IOException("This file is not a supported Xbox 360 disc image.");
            Entry xex = Files.Find(e => e.Name.Equals("default.xex", StringComparison.OrdinalIgnoreCase));
            if (xex == null || xex.Size > 128 * 1024 * 1024) throw new IOException("This disc does not contain Saints Row.");
            file.Position = xex.Offset;
            byte[] data = reader.ReadBytes(checked((int)xex.Size));
            string hash;
            using (var sha = SHA256.Create()) hash = BitConverter.ToString(sha.ComputeHash(data)).Replace("-", "");
            if (hash != "F987E6F0FF66367888F4CF4FAC334E350CE0A309BD50A7E2EFA45873FFA190F4")
                throw new IOException("This Saints Row disc version is not supported. Use the World Xbox 360 release (English, French, German, Spanish and Italian).");
        } catch { Dispose(); throw; }
    }
    void WalkDirectory(uint sector, uint size, string prefix, int depth) {
        if (depth > 64 || size > 32 * 1024 * 1024 || !directories.Add(sector)) throw new IOException("The disc directory is damaged.");
        long start = partition + (long)sector * 2048;
        Check(start, size);
        if (size == 0) return;
        file.Position = start;
        byte[] table = reader.ReadBytes((int)size);
        var pending = new Stack<int>(); var visited = new HashSet<int>(); pending.Push(0);
        while (pending.Count != 0) {
            int at = pending.Pop();
            if (at < 0 || at + 14 > table.Length || !visited.Add(at)) throw new IOException("The disc directory is damaged.");
            int left = BitConverter.ToUInt16(table, at) * 4, right = BitConverter.ToUInt16(table, at + 2) * 4;
            uint child = BitConverter.ToUInt32(table, at + 4), length = BitConverter.ToUInt32(table, at + 8);
            int flags = table[at + 12], count = table[at + 13];
            if (count == 0 || at + 14 + count > table.Length) throw new IOException("The disc has an invalid filename.");
            string name = Encoding.GetEncoding(1252).GetString(table, at + 14, count);
            if (name == "." || name == ".." || name.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0 || name.EndsWith(".") || name.EndsWith(" ")) throw new IOException("The disc has an unsafe filename.");
            string stem = name.Split('.')[0].ToUpperInvariant();
            if (stem == "CON" || stem == "PRN" || stem == "AUX" || stem == "NUL" ||
                (stem.Length == 4 && (stem.StartsWith("COM") || stem.StartsWith("LPT")) && stem[3] >= '1' && stem[3] <= '9'))
                throw new IOException("The disc has an unsafe filename.");
            string full = prefix.Length == 0 ? name : prefix + "/" + name;
            if (!paths.Add(full)) throw new IOException("The disc contains duplicate filenames.");
            if (left != 0) pending.Push(left);
            if (right != 0) pending.Push(right);
            if ((flags & 16) != 0) { if (!name.Equals("$SystemUpdate", StringComparison.OrdinalIgnoreCase)) WalkDirectory(child, length, full, depth + 1); }
            else if (!name.Equals("layer1filler.bin", StringComparison.OrdinalIgnoreCase) && !name.Equals("layer2filler.bin", StringComparison.OrdinalIgnoreCase)) {
                long offset = partition + (long)child * 2048; Check(offset, length);
                Files.Add(new Entry { Name = full, Offset = offset, Size = length });
            }
        }
    }
    void Check(long offset, long size) { if (offset < partition || size < 0 || offset > file.Length - size) throw new IOException("The disc image is incomplete or damaged."); }

    /// inst53: the engine reads only the disc's packfiles folder.
    public List<Entry> Packfiles() {
        var l = Files.FindAll(e => e.Name.StartsWith("packfiles/", StringComparison.OrdinalIgnoreCase) && e.Name.IndexOf('/', 10) < 0);
        if (!l.Exists(e => e.Name.EndsWith(".vpp_xbox2", StringComparison.OrdinalIgnoreCase))) throw new IOException("This disc has no Saints Row packfiles.");
        return l;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CreateHardLink(string newFile, string existingFile, IntPtr security);

    public string Hash(Entry e, CancellationToken cancel) {
        using (var sha = SHA256.Create()) {
            byte[] buffer = new byte[1 << 20]; file.Position = e.Offset; long left = e.Size;
            while (left > 0) {
                cancel.ThrowIfCancellationRequested();
                int n = file.Read(buffer, 0, (int)Math.Min(buffer.Length, left));
                if (n == 0) throw new EndOfStreamException("The disc image is incomplete.");
                sha.TransformBlock(buffer, 0, n, null, 0); left -= n;
            }
            sha.TransformFinalBlock(buffer, 0, 0);
            return BitConverter.ToString(sha.Hash).Replace("-", "");
        }
    }
    static string HashFile(string path) {
        using (var sha = SHA256.Create()) using (var f = File.OpenRead(path)) return BitConverter.ToString(sha.ComputeHash(f)).Replace("-", "");
    }

    /// Copies `entries` into `folder` (disc path minus the first folder). Test only: with `linkFrom`, entries of
    /// at least `linkMin` bytes are SHA-256 compared with linkFrom\<same name> and hard-linked instead of copied
    /// (keeps test installs at ~0 bytes); every copied file is also hash-checked against linkFrom.
    public string Extract(List<Entry> entries, string folder, string linkFrom, long linkMin, Action<int,string> progress, CancellationToken cancel) {
        long total = 0, done = 0; foreach (var entry in entries) total += entry.Size;
        byte[] buffer = new byte[1024 * 1024];
        int copied = 0, linked = 0, verified = 0; long copiedBytes = 0;
        string root = Path.GetFullPath(folder) + Path.DirectorySeparatorChar;
        foreach (var entry in entries) {
            cancel.ThrowIfCancellationRequested();
            string rel = entry.Name.Substring(entry.Name.IndexOf('/') + 1).Replace('/', Path.DirectorySeparatorChar);
            string path = Path.GetFullPath(Path.Combine(folder, rel));
            if (!path.StartsWith(root, StringComparison.OrdinalIgnoreCase)) throw new IOException("Invalid destination path.");
            Directory.CreateDirectory(Path.GetDirectoryName(path));
            string reference = linkFrom == null ? null : Path.Combine(linkFrom, rel);
            if (reference != null && entry.Size >= linkMin) {
                if (!File.Exists(reference) || new FileInfo(reference).Length != entry.Size) throw new IOException("link-from: missing or different size: " + reference);
                if (Hash(entry, cancel) != HashFile(reference)) throw new IOException("link-from: hash differs: " + reference);
                if (!CreateHardLink(path, reference, IntPtr.Zero)) throw new IOException("link-from: CreateHardLink failed " + Marshal.GetLastWin32Error() + ": " + path);
                linked++; verified++; done += entry.Size;
                progress((int)(done * 95 / Math.Max(1, total)), "Installing game files…");
                continue;
            }
            file.Position = entry.Offset;
            using (var output = new FileStream(path, FileMode.CreateNew, FileAccess.Write)) {
                long remaining = entry.Size;
                while (remaining > 0) {
                    cancel.ThrowIfCancellationRequested();
                    int n = file.Read(buffer, 0, (int)Math.Min(buffer.Length, remaining));
                    if (n == 0) throw new EndOfStreamException("The disc image is incomplete.");
                    output.Write(buffer, 0, n); remaining -= n; done += n;
                    progress((int)(done * 95 / Math.Max(1, total)), "Installing game files…");
                }
            }
            copied++; copiedBytes += entry.Size;
            if (reference != null) { if (HashFile(path) != HashFile(reference)) throw new IOException("copy differs from reference: " + rel); verified++; }
        }
        return String.Format("files {0} (copied {1} = {2} bytes, linked {3}, hash-verified {4}), total {5} bytes", entries.Count, copied, copiedBytes, linked, verified, total);
    }
    public void Dispose() { reader.Dispose(); }
}

static class Sr2 {
    /// feedback55 (user 2026-11-30 12:44 local): BOTH games are mandatory - Setup will not install without a valid
    /// Saints Row 2 PC folder. Set to false to make Saints Row 2 optional again (release switch, one place).
    public const bool RequiredGame = true;
    /// Archives the engine reads from the Saints Row 2 PC install (crates sr2_vpp/sr2_tables users).
    public static readonly string[] Required = { "anims.vpp_pc", "common.vpp_pc", "meshes.vpp_pc", "pegs.vpp_pc", "textures.vpp_pc" };
    public static string Missing(string dir) {
        if (String.IsNullOrEmpty(dir) || !Directory.Exists(dir)) return "folder not found";
        var miss = new List<string>();
        foreach (string f in Required) if (!File.Exists(Path.Combine(dir, f))) miss.Add(f);
        return miss.Count == 0 ? null : "missing " + String.Join(", ", miss.ToArray());
    }
    /// Same search as the engine's sr2_vpp.rs find_sr2_install (Steam default + libraryfolders.vdf + D/E/F libraries).
    public static string Detect() {
        var libs = new List<string>();
        var steams = new List<string> { @"C:\Program Files (x86)\Steam", @"C:\Program Files\Steam" };
        foreach (string s in steams.ToArray()) {
            libs.Add(s);
            try {
                string vdf = Path.Combine(s, @"steamapps\libraryfolders.vdf");
                if (File.Exists(vdf)) foreach (string line in File.ReadAllLines(vdf)) {
                    string l = line.Trim();
                    if (l.StartsWith("\"path\"")) libs.Add(l.Substring(6).Trim().Trim('"').Replace(@"\\", @"\"));
                }
            } catch { }
        }
        foreach (string d in new[] { "D:", "E:", "F:" }) { libs.Add(d + @"\SteamLibrary"); libs.Add(d + @"\Steam"); }
        // feedback55: registry - Steam's own install path and the SR2 uninstall entry (Steam app 9480).
        foreach (var k in new[] { new[] { @"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Steam App 9480", "InstallLocation" },
                                  new[] { @"HKEY_LOCAL_MACHINE\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Steam App 9480", "InstallLocation" } }) {
            try { string v = Registry.GetValue(k[0], k[1], null) as string; if (!String.IsNullOrEmpty(v) && Missing(v) == null) return v; } catch { }
        }
        foreach (var k in new[] { new[] { @"HKEY_CURRENT_USER\Software\Valve\Steam", "SteamPath" }, new[] { @"HKEY_LOCAL_MACHINE\SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath" }, new[] { @"HKEY_LOCAL_MACHINE\SOFTWARE\Valve\Steam", "InstallPath" } }) {
            try {
                string v = Registry.GetValue(k[0], k[1], null) as string;
                if (String.IsNullOrEmpty(v)) continue;
                v = v.Replace('/', '\\'); libs.Add(v);
                string vdf = Path.Combine(v, @"steamapps\libraryfolders.vdf");
                if (File.Exists(vdf)) foreach (string line in File.ReadAllLines(vdf)) { string l = line.Trim(); if (l.StartsWith("\"path\"")) libs.Add(l.Substring(6).Trim().Trim('"').Replace(@"\\", @"\")); }
            } catch { }
        }
        foreach (string l in libs) {
            string p = Path.Combine(l, @"steamapps\common\Saints Row 2");
            if (Missing(p) == null) return p;
        }
        return null;
    }
}

/// feedback55: .lnk shortcuts through the Windows Script Host (late bound, no extra references).
static class Shortcuts {
    public static string DesktopDir() { return Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory); }
    public static string StartMenuDir() { return Environment.GetFolderPath(Environment.SpecialFolder.Programs); }
    public static void Create(string lnk, string target, string workDir, string icon, string description) {
        Type t = Type.GetTypeFromProgID("WScript.Shell");
        if (t == null) throw new IOException("Windows Script Host is not available.");
        object shell = Activator.CreateInstance(t);
        try {
            object sc = t.InvokeMember("CreateShortcut", BindingFlags.InvokeMethod, null, shell, new object[] { lnk });
            try {
                Type st = sc.GetType();
                st.InvokeMember("TargetPath", BindingFlags.SetProperty, null, sc, new object[] { target });
                st.InvokeMember("WorkingDirectory", BindingFlags.SetProperty, null, sc, new object[] { workDir });
                st.InvokeMember("IconLocation", BindingFlags.SetProperty, null, sc, new object[] { icon + ",0" });
                st.InvokeMember("Description", BindingFlags.SetProperty, null, sc, new object[] { description });
                st.InvokeMember("Save", BindingFlags.InvokeMethod, null, sc, null);
            } finally { Marshal.FinalReleaseComObject(sc); }
        } finally { Marshal.FinalReleaseComObject(shell); }
    }
    /// Creates "Stilwater.lnk" in each folder given (null = skip). Returns what was made; a failed shortcut never fails the install.
    public static string Make(string destination, string desktopDir, string startMenuDir) {
        var made = new List<string>();
        string target = Path.Combine(destination, "Stilwater.exe"), icon = Path.Combine(destination, "Engine", "stilwater.exe");
        foreach (var dir in new[] { Tuple.Create("Desktop", desktopDir), Tuple.Create("Start menu", startMenuDir) }) {
            if (dir.Item2 == null) continue;
            try {
                Directory.CreateDirectory(dir.Item2);
                string lnk = Path.Combine(dir.Item2, "Stilwater.lnk");
                Create(lnk, target, destination, File.Exists(icon) ? icon : target, "Stilwater - a Saints Row engine");
                if (!File.Exists(lnk)) throw new IOException("not written");
                made.Add(dir.Item1 + " shortcut " + lnk);
            } catch (Exception e) { made.Add(dir.Item1 + " shortcut FAILED (" + e.Message + ")"); }
        }
        return made.Count == 0 ? "no shortcuts" : String.Join("; ", made.ToArray());
    }
}

static class Install {
    public static string Run(string iso, string destination, string sr2, string linkFrom, Action<int,string> progress, CancellationToken cancel, long linkMin = 32L << 20) {
        destination = Path.GetFullPath(destination).TrimEnd(Path.DirectorySeparatorChar);
        if (Directory.Exists(destination) || File.Exists(destination)) throw new IOException("Choose a new, empty installation location. Existing folders are left untouched.");
        string parent = Path.GetDirectoryName(destination);
        if (String.IsNullOrEmpty(parent)) throw new IOException("Choose a folder, not a drive root.");
        if (sr2 == null && Sr2.RequiredGame) throw new IOException("Saints Row 2 for PC is required. Choose your Saints Row 2 folder (the one with anims.vpp_pc)."); // feedback55
        if (sr2 != null) { sr2 = Path.GetFullPath(sr2).TrimEnd(Path.DirectorySeparatorChar); string m = Sr2.Missing(sr2); if (m != null) throw new IOException("Saints Row 2 folder not usable (" + m + "): " + sr2); }
        progress(0, "Checking your disc…");
        using (var disc = new Disc(iso)) {
            var packs = disc.Packfiles();
            long needed = 200L * 1024 * 1024; foreach (var e in packs) needed += e.Size;
            var drive = new DriveInfo(Path.GetPathRoot(destination));
            if (linkFrom == null && drive.IsReady && drive.AvailableFreeSpace < needed) throw new IOException("There is not enough free space at this location (" + (needed >> 30) + " GB needed).");
            Directory.CreateDirectory(parent);
            string staging = Path.Combine(parent, ".stilwater-install-" + Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(staging);
            try {
                string report = disc.Extract(packs, Path.Combine(staging, "Game", "packfiles"), linkFrom, linkMin, progress, cancel);
                progress(96, "Installing the engine…"); cancel.ThrowIfCancellationRequested();
                using (Stream payload = Assembly.GetExecutingAssembly().GetManifestResourceStream("payload.zip"))
                using (var archive = new ZipArchive(payload, ZipArchiveMode.Read)) {
                    foreach (var entry in archive.Entries) {
                        cancel.ThrowIfCancellationRequested();
                        string path = Path.GetFullPath(Path.Combine(staging, entry.FullName));
                        if (!path.StartsWith(staging + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase)) throw new IOException("Invalid setup package.");
                        Directory.CreateDirectory(Path.GetDirectoryName(path));
                        if (entry.Name.Length != 0) entry.ExtractToFile(path, false);
                    }
                }
                if (!File.Exists(Path.Combine(staging, "Engine", "stilwater.exe")) || !File.Exists(Path.Combine(staging, "Stilwater.exe"))) throw new IOException("Invalid setup package (engine missing).");
                File.WriteAllText(Path.Combine(staging, "stilwater.ini"), "; Stilwater settings (Setup). sr2 = Saints Row 2 PC folder, empty = Saints Row 1 content only\r\nsr2=" + (sr2 ?? "") + "\r\n");
                cancel.ThrowIfCancellationRequested();
                // A virus scanner may still have a new file open; Windows then refuses the rename. Wait instead of losing the install.
                for (int t = 0; ; t++) {
                    try { Directory.Move(staging, destination); break; }
                    catch (IOException) { if (t >= 120 || Directory.Exists(destination)) throw; }
                    catch (UnauthorizedAccessException) { if (t >= 120) throw; }
                    if (t == 4) progress(98, "Waiting for Windows to finish checking the new files…");
                    if (cancel.WaitHandle.WaitOne(500)) cancel.ThrowIfCancellationRequested();
                }
                progress(100, "Ready to play.");
                return report + "; sr2=" + (sr2 ?? "(none)");
            } finally { if (Directory.Exists(staging)) Directory.Delete(staging, true); }
        }
    }
}

sealed class SetupForm : Form {
    readonly TextBox iso = new TextBox(), folder = new TextBox(), sr2 = new TextBox();
    readonly CheckBox useSr2 = new CheckBox();
    readonly CheckBox desktopBox = new CheckBox(), startBox = new CheckBox(), launchNow = new CheckBox(); // feedback55
    readonly TextBox donePath = new TextBox(); readonly Button openFolder = new Button(); readonly Label doneTitle = new Label(), doneText = new Label(); // feedback55: final page
    readonly List<Control> page1 = new List<Control>();
    readonly Button install = new Button(), cancel = new Button(), browseIso = new Button(), browseFolder = new Button(), browseSr2 = new Button();
    readonly Label status = new Label(); readonly ProgressBar progress = new ProgressBar();
    CancellationTokenSource cancellation; bool busy, ready;
    public SetupForm() {
        Text = "Stilwater 0.1 Setup"; ClientSize = new Size(600, 470); Font = new Font("Segoe UI", 10);
        FormBorderStyle = FormBorderStyle.FixedDialog; MaximizeBox = false; StartPosition = FormStartPosition.CenterScreen;
        BackColor = Color.FromArgb(248,248,250);
        Controls.Add(new Label { Text = "Stilwater", Font = new Font("Segoe UI", 24, FontStyle.Bold), Bounds = new Rectangle(28,22,540,48) });
        Controls.Add(new Label { Text = "A Saints Row engine. Uses the game files from your own Xbox 360 disc image.", Bounds = new Rectangle(30,77,560,28) });
        Controls.Add(new Label { Text = "Saints Row disc image (.iso, required)", Bounds = new Rectangle(30,115,520,23) });
        iso.SetBounds(30,141,440,28); browseIso.Text = "Browse…"; browseIso.SetBounds(480,139,90,30);
        Controls.Add(new Label { Text = "Install location (a new folder - pick any place with Browse…)", Bounds = new Rectangle(30,180,520,23) });
        folder.SetBounds(30,206,440,28); folder.Text = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Games", "Stilwater");
        browseFolder.Text = "Browse…"; browseFolder.SetBounds(480,204,90,30);
        useSr2.Text = "Use Saints Row 2 content (optional, needs Saints Row 2 for PC)"; useSr2.SetBounds(30,248,540,26);
        sr2.SetBounds(30,278,440,28); browseSr2.Text = "Browse…"; browseSr2.SetBounds(480,276,90,30);
        string found = Sr2.Detect(); sr2.Text = found ?? ""; useSr2.Checked = found != null;
        sr2.Enabled = browseSr2.Enabled = useSr2.Checked;
        useSr2.CheckedChanged += delegate { sr2.Enabled = browseSr2.Enabled = useSr2.Checked && !busy; Validate(); };
        if (Sr2.RequiredGame) { useSr2.Text = "Saints Row 2 for PC (required) - the folder with anims.vpp_pc"; useSr2.Checked = true; useSr2.Enabled = false; useSr2.AutoCheck = false; sr2.Enabled = browseSr2.Enabled = true; } // feedback55
        // feedback55: shortcuts (per user, ticked by default)
        desktopBox.Text = "Desktop shortcut"; desktopBox.Checked = true; desktopBox.SetBounds(30,318,250,26);
        startBox.Text = "Start menu shortcut"; startBox.Checked = true; startBox.SetBounds(300,318,270,26);
        status.SetBounds(30,350,540,48); status.Text = "Your disc image is only read, never changed." + (found != null ? " Saints Row 2 found." : "");
        progress.SetBounds(30,404,540,8); install.Text = "Install"; install.SetBounds(450,424,120,36); cancel.Text = "Close"; cancel.SetBounds(320,424,120,36);
        Controls.AddRange(new Control[] { iso, folder, browseIso, browseFolder, useSr2, sr2, browseSr2, desktopBox, startBox, status, progress, install, cancel });
        foreach (Control c in Controls) if (c != install && c != cancel && !(c is Label && ((Label)c).Font.Size >= 24)) page1.Add(c);
        // feedback55: final page (hidden until the install finished)
        doneTitle.Text = "Stilwater is installed"; doneTitle.Font = new Font("Segoe UI", 14, FontStyle.Bold); doneTitle.SetBounds(30,90,540,32);
        var where = new Label { Text = "Installed to:", Bounds = new Rectangle(30,132,540,23) };
        donePath.ReadOnly = true; donePath.SetBounds(30,158,440,28); openFolder.Text = "Open folder"; openFolder.SetBounds(480,156,90,30);
        doneText.SetBounds(30,200,540,140);
        launchNow.Text = "Start Stilwater now"; launchNow.Checked = true; launchNow.SetBounds(30,352,540,26);
        var finalPage = new Control[] { doneTitle, where, donePath, openFolder, doneText, launchNow };
        foreach (Control c in finalPage) { c.Visible = false; Controls.Add(c); }
        iso.TextChanged += delegate { Validate(); }; sr2.TextChanged += delegate { Validate(); }; folder.TextChanged += delegate { Validate(); }; // feedback55
        Validate();
        openFolder.Click += delegate { try { System.Diagnostics.Process.Start("explorer.exe", "\"" + donePath.Text + "\""); } catch { } };
        browseIso.Click += delegate { using (var d = new OpenFileDialog { Filter = "Xbox 360 disc image|*.iso", CheckFileExists = true }) if (d.ShowDialog() == DialogResult.OK) iso.Text = d.FileName; };
        browseFolder.Click += delegate { using (var d = new FolderBrowserDialog { Description = "Choose the parent folder for Stilwater" }) if (d.ShowDialog() == DialogResult.OK) folder.Text = Path.Combine(d.SelectedPath, "Stilwater"); };
        browseSr2.Click += delegate { using (var d = new FolderBrowserDialog { Description = "Choose your Saints Row 2 (PC) folder - the one with anims.vpp_pc" }) if (d.ShowDialog() == DialogResult.OK) sr2.Text = d.SelectedPath; };
        cancel.Click += delegate { if (busy) { cancellation.Cancel(); status.Text = "Cancelling…"; } else Close(); };
        FormClosing += delegate(object sender, FormClosingEventArgs e) { if (busy) { cancellation.Cancel(); e.Cancel = true; } };
        install.Click += async delegate {
            if (ready) { if (launchNow.Checked) StartGame(donePath.Text); Close(); return; } // feedback55: Finish
            string source = iso.Text, target = folder.Text, sr2dir = useSr2.Checked ? sr2.Text : null;
            string deskDir = desktopBox.Checked ? Shortcuts.DesktopDir() : null, startDir = startBox.Checked ? Shortcuts.StartMenuDir() : null; // feedback55
            if (sr2dir != null) { string m = Sr2.Missing(sr2dir); if (m != null) { MessageBox.Show(this, "That Saints Row 2 folder can't be used (" + m + ").\nChoose the folder that contains anims.vpp_pc, or untick the Saints Row 2 box.", Text, MessageBoxButtons.OK, MessageBoxIcon.Warning); return; } }
            busy = true; cancellation = new CancellationTokenSource();
            install.Enabled = iso.Enabled = folder.Enabled = browseIso.Enabled = browseFolder.Enabled = useSr2.Enabled = sr2.Enabled = browseSr2.Enabled = desktopBox.Enabled = startBox.Enabled = false; cancel.Text = "Cancel";
            var reporter = new Progress<Tuple<int,string>>(p => { progress.Value = p.Item1; status.Text = p.Item2; });
            try {
                await Task.Run(() => Install.Run(source, target, sr2dir, null, (n,s) => ((IProgress<Tuple<int,string>>)reporter).Report(Tuple.Create(n,s)), cancellation.Token));
                string full = Path.GetFullPath(target).TrimEnd(Path.DirectorySeparatorChar);
                string made = Shortcuts.Make(full, deskDir, startDir); // feedback55
                ready = true; ShowFinal(full, deskDir != null, startDir != null, made.Contains("FAILED"), sr2dir != null);
            } catch (OperationCanceledException) { status.Text = "Installation cancelled. Nothing was installed."; progress.Value = 0; }
            catch (Exception e) { status.Text = "Installation could not finish."; MessageBox.Show(this, e.Message, Text, MessageBoxButtons.OK, MessageBoxIcon.Error); }
            finally {
                busy = false; cancellation.Dispose(); install.Enabled = true; cancel.Text = "Close";
                iso.Enabled = folder.Enabled = browseIso.Enabled = browseFolder.Enabled = desktopBox.Enabled = startBox.Enabled = !ready;
                useSr2.Enabled = !ready && !Sr2.RequiredGame; if (!ready) Validate(); // feedback55
                sr2.Enabled = browseSr2.Enabled = !ready && useSr2.Checked;
            }
        };
    }
    /// feedback55: Install stays disabled (with the reason in the status line) until the disc image and - when
    /// Sr2.RequiredGame - the Saints Row 2 folder are both valid.
    string isoChecked; string isoError;
    void Validate() {
        if (busy || ready) return;
        string why = null;
        string p = iso.Text.Trim('"', ' ');
        if (p.Length == 0) why = "Choose your Saints Row (Xbox 360) disc image (.iso).";
        else if (!File.Exists(p)) why = "Saints Row disc image not found: " + p;
        else {
            if (isoChecked != p) { isoChecked = p; try { using (new Disc(p)) { } isoError = null; } catch (Exception e) { isoError = e.Message; } }
            if (isoError != null) why = isoError;
        }
        string m = useSr2.Checked ? Sr2.Missing(sr2.Text.Trim('"', ' ')) : null;
        string sr2Why = m == null ? null : (sr2.Text.Trim().Length == 0 ? "Choose your Saints Row 2 (PC) folder" + (Sr2.RequiredGame ? " - both games are needed." : ".") : "That Saints Row 2 folder can't be used (" + (m.Length > 48 ? m.Substring(0, m.IndexOf(',') < 0 ? m.Length : m.IndexOf(',')) + " and more" : m) + ").");
        if (why != null && sr2Why != null) why = why + "\r\n" + sr2Why; else if (why == null) why = sr2Why;
        if (why == null && folder.Text.Trim().Length == 0) why = "Choose an install location.";
        install.Enabled = why == null;
        status.ForeColor = why == null ? Color.DarkGreen : Color.Firebrick;
        status.Text = why ?? ("Saints Row disc OK. " + (useSr2.Checked ? "Saints Row 2 OK. " : "") + "Ready to install.");
    }
    /// feedback55: tests / previews - fill the first page.
    public void Fill(string isoPath, string sr2Path) { iso.Text = isoPath; sr2.Text = sr2Path; Validate(); }

    /// feedback55: final page - where the game is, which shortcuts were made, Start now + Finish.
    void ShowFinal(string path, bool desk, bool start, bool failed, bool withSr2) {
        foreach (Control c in page1) c.Visible = false;
        foreach (Control c in new Control[] { doneTitle, donePath, openFolder, doneText, launchNow }) c.Visible = true;
        foreach (Control c in Controls) if (c is Label && c.Text == "Installed to:") c.Visible = true;
        donePath.Text = path;
        var how = new StringBuilder();
        if (desk || start) how.Append("Start the game from the Stilwater shortcut on your " + (desk && start ? "Desktop or in the Start menu" : desk ? "Desktop" : "Start menu") + ", or ");
        else how.Append("Start the game with ");
        how.Append((desk || start) ? "Stilwater.exe in this folder." : "Stilwater.exe in this folder (no shortcuts were made).");
        if (failed) how.Append("\r\nA shortcut could not be created; use Stilwater.exe in the folder above.");
        how.Append("\r\n\r\n" + (withSr2 ? "Saints Row 2 content is on (stilwater.ini)." : "Saints Row 1 content only (add a Saints Row 2 folder in stilwater.ini: sr2=...)."));
        how.Append("\r\nLogs and screenshots go to the Engine folder. To uninstall, delete this folder and the shortcuts.");
        doneText.Text = how.ToString();
        install.Text = "Finish"; install.Enabled = true; cancel.Visible = false; progress.Visible = false; status.Visible = false;
    }
    static void StartGame(string dest) {
        try { System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(Path.Combine(dest, "Stilwater.exe")) { WorkingDirectory = dest }); } catch { }
    }
    /// Unattended (tests): --install <iso> <new folder> <result.txt> [--sr2 <folder> | --sr2 auto] [--link-from <packfiles folder> [--link-min <bytes>]]
    /// --preview <png>: renders the setup window to an image (no install).
    [STAThread] static int Main(string[] args) {
        if (args.Length >= 4 && args[0] == "--install") {
            try {
                string sr2 = null, link = null, desk = null, start = null; long linkMin = 32L << 20;
                for (int i = 4; i + 1 < args.Length; i += 2) {
                    if (args[i] == "--sr2") sr2 = args[i + 1] == "auto" ? Sr2.Detect() : args[i + 1];
                    else if (args[i] == "--link-from") link = args[i + 1];
                    else if (args[i] == "--link-min") linkMin = Int64.Parse(args[i + 1]);
                    else if (args[i] == "--desktop-dir") desk = args[i + 1] == "user" ? Shortcuts.DesktopDir() : args[i + 1]; // feedback55
                    else if (args[i] == "--startmenu-dir") start = args[i + 1] == "user" ? Shortcuts.StartMenuDir() : args[i + 1]; // feedback55
                    else throw new ArgumentException("unknown option " + args[i]);
                }
                string report = Install.Run(args[1], args[2], sr2, link, (n,s) => {}, CancellationToken.None, linkMin);
                string made = (desk != null || start != null) ? "; " + Shortcuts.Make(Path.GetFullPath(args[2]).TrimEnd(Path.DirectorySeparatorChar), desk, start) : ""; // feedback55
                File.WriteAllText(args[3], "OK " + report + made); return 0;
            } catch (Exception e) { File.WriteAllText(args[3], e.ToString()); return 1; }
        }
        Application.EnableVisualStyles(); Application.SetCompatibleTextRenderingDefault(false);
        if ((args.Length == 2 || args.Length == 3 || args.Length == 5) && args[0] == "--preview") { // feedback55: --preview <png> final = the final page
            using (var f = new SetupForm()) { if (args.Length == 5 && args[2] == "fill") f.Fill(args[3], args[4] == "none" ? "" : args[4]); else if (args.Length == 3) f.ShowFinal(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Games", "Stilwater"), true, true, false, true); f.StartPosition = FormStartPosition.Manual; f.Location = new Point(-30000, -30000); f.ShowInTaskbar = false; f.Show(); Application.DoEvents(); using (var bmp = new Bitmap(f.Width, f.Height)) { f.DrawToBitmap(bmp, new Rectangle(0, 0, f.Width, f.Height)); bmp.Save(args[1]); } }
            return 0;
        }
        Application.Run(new SetupForm()); return 0;
    }
}
