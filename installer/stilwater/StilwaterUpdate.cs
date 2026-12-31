// update191: the launcher's updater. After the game has started it asks GitHub for the newest release and notes the version; the next
// start offers it. An update = Stilwater-Update.zip of that release (the same files Setup installs). It replaces program files only:
// Game\, stilwater.ini, saves, options and added mods are not in the zip. Replaced files go to "Previous version".
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.IO.Compression;
using System.Net;
using System.Security.Cryptography;
using System.Threading;
using System.Web.Script.Serialization;
using System.Windows.Forms;

static class Updater {
#if UPDATE_TEST
    const string Api = "http://127.0.0.1:8191/latest.json", Files = "http://127.0.0.1:8191/";
#else
    const string Api = "https://api.github.com/repos/whompay/Stilwater/releases/latest", Files = "https://github.com/whompay/Stilwater/releases/download/";
#endif
    const string Asset = "Stilwater-Update.zip", Note = "update.txt", Old = "Previous version", New = ".update-new", Mark = ".update-running";
    sealed class Release { public Version Version; public string Url, Sha; public long Size; }

    static Version Own { get { return Short(typeof(Updater).Assembly.GetName().Version); } }
    static Version Short(Version v) { return new Version(v.Major, v.Minor, Math.Max(0, v.Build)); }
    static Version Parse(string s) { Version v; return Version.TryParse((s ?? "").Trim().TrimStart('v', 'V'), out v) ? Short(v) : null; }
    static string Text(Version v) { return v.Build > 0 ? v.ToString(3) : v.ToString(2); }

    static HttpWebRequest Request(string url, int timeout) {
        ServicePointManager.SecurityProtocol |= (SecurityProtocolType)3072; // TLS 1.2
        var r = (HttpWebRequest)WebRequest.Create(url);
        r.UserAgent = "Stilwater"; r.Timeout = timeout; r.ReadWriteTimeout = 30000;
        return r;
    }
    static Release Newest() {
        string json;
        using (var a = Request(Api, 10000).GetResponse()) using (var s = new StreamReader(a.GetResponseStream())) json = s.ReadToEnd();
        var d = (Dictionary<string, object>)new JavaScriptSerializer { MaxJsonLength = 8 << 20 }.DeserializeObject(json);
        var r = new Release { Version = Parse(d["tag_name"] as string) };
        if (r.Version == null) return null;
        foreach (Dictionary<string, object> f in (object[])d["assets"]) if ((f["name"] as string) == Asset) {
            object digest; f.TryGetValue("digest", out digest);
            r.Url = f["browser_download_url"] as string; r.Size = Convert.ToInt64(f["size"]); r.Sha = digest as string;
        }
        return r.Url != null && r.Url.StartsWith(Files, StringComparison.Ordinal) && r.Sha != null && r.Sha.StartsWith("sha256:") ? r : null;
    }

    /// In the background, after the game has started: note a newer version for the next start. Never bothers the player.
    public static void Look(string root) {
        try {
            var r = Newest(); string note = Path.Combine(root, "Engine", Note);
            if (r == null || r.Version <= Own) return;
            foreach (string l in File.Exists(note) ? File.ReadAllLines(note) : new string[0]) if (l == "skip " + r.Version || l == "new " + r.Version) return;
            File.WriteAllText(note, "new " + r.Version + "\r\n");
        } catch { }
    }

    /// Before the game starts. True = files were replaced, start the new launcher.
    public static bool Offer(string root, bool now) {
        string note = Path.Combine(root, "Engine", Note); Version v = null;
        Recover(root);
        if (!now) {
            if (File.Exists(note)) foreach (string l in File.ReadAllLines(note)) if (l.StartsWith("new ")) v = Parse(l.Substring(4));
            if (v == null) return false;
            if (v <= Own) { File.Delete(note); return false; }
            var a = MessageBox.Show("Stilwater " + Text(v) + " is ready. You have " + Text(Own) + ".\n\nUpdate now? Your saves, settings, mods and game files are kept.\n\nIf you choose No, you won't be asked about this version again.",
                "Stilwater update", MessageBoxButtons.YesNo, MessageBoxIcon.Information);
            if (a != DialogResult.Yes) { File.WriteAllText(note, "skip " + v + "\r\n"); return false; }
        }
        using (var w = new UpdateWindow(root)) {
            w.ShowDialog();
            if (w.Error != null) MessageBox.Show("The update did not work, and nothing was changed.\n\n" + w.Error + "\n\nYou can keep playing, and Stilwater will ask again next time.", "Stilwater update", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            else if (w.Current) MessageBox.Show("You already have the newest version (" + Text(Own) + ").", "Stilwater update", MessageBoxButtons.OK, MessageBoxIcon.Information);
            return w.Done;
        }
    }

    /// Returns false when there is nothing newer.
    public static bool Run(string root, Action<int, string> progress, CancellationToken cancel) {
        root = Path.GetFullPath(root).TrimEnd('\\');
        progress(0, "Looking for the newest version…");
        var r = Newest();
        if (r == null) throw new IOException("The newest release has no update file.");
        if (r.Version <= Own) return false;
        CheckNotRunning(root);
        if (new DriveInfo(Path.GetPathRoot(root)).AvailableFreeSpace < r.Size * 6 + (100L << 20)) throw new IOException("There is not enough free space on this drive.");
        string fresh = Path.Combine(root, New), zip = Path.Combine(fresh, "update.zip");
        Remove(fresh); Directory.CreateDirectory(fresh);
        try {
            Download(r, zip, progress, cancel);
            progress(82, "Unpacking…");
            string files = Path.Combine(fresh, "files");
            using (var z = ZipFile.OpenRead(zip)) foreach (var e in z.Entries) {
                cancel.ThrowIfCancellationRequested();
                string to = Path.GetFullPath(Path.Combine(files, e.FullName));
                if (!to.StartsWith(files + "\\", StringComparison.OrdinalIgnoreCase)) throw new IOException("The update file is damaged.");
                Directory.CreateDirectory(Path.GetDirectoryName(to));
                if (e.Name.Length != 0) e.ExtractToFile(to, false);
            }
            if (!File.Exists(Path.Combine(files, "Stilwater.exe")) || !File.Exists(Path.Combine(files, "Engine", "stilwater.exe"))) throw new IOException("The update file is damaged.");
            cancel.ThrowIfCancellationRequested();
            progress(92, "Replacing files…");
            CheckNotRunning(root);
            Swap(root, files);
        } finally { Remove(fresh); }
        try { File.Delete(Path.Combine(root, "Engine", Note)); } catch (IOException) { }
        progress(100, "Done.");
        return true;
    }

    static void Download(Release r, string zip, Action<int, string> progress, CancellationToken cancel) {
        using (var a = Request(r.Url, 20000).GetResponse()) using (var from = a.GetResponseStream()) using (var to = File.Create(zip)) {
            var b = new byte[1 << 16]; long done = 0; int n;
            while ((n = from.Read(b, 0, b.Length)) > 0) {
                cancel.ThrowIfCancellationRequested();
                to.Write(b, 0, n); done += n;
                if (done > r.Size) break;
                progress((int)(done * 80 / Math.Max(1, r.Size)), "Downloading " + Text(r.Version) + ": " + (done >> 20) + " of " + (r.Size >> 20) + " MB");
            }
        }
        progress(80, "Checking the download…");
        if (new FileInfo(zip).Length != r.Size || !("sha256:" + Hash(zip)).Equals(r.Sha, StringComparison.OrdinalIgnoreCase)) throw new IOException("The download is incomplete or damaged.");
    }
    static string Hash(string f) { using (var h = SHA256.Create()) using (var s = File.OpenRead(f)) return BitConverter.ToString(h.ComputeHash(s)).Replace("-", ""); }

    static void CheckNotRunning(string root) {
        string exe = Path.Combine(root, "Engine", "stilwater.exe");
        foreach (var p in Process.GetProcessesByName("stilwater")) try { if (p.MainModule.FileName.Equals(exe, StringComparison.OrdinalIgnoreCase)) throw new IOException("Stilwater is still running. Close the game first."); } catch (System.ComponentModel.Win32Exception) { } catch (InvalidOperationException) { }
    }

    static void Swap(string root, string files) {
        string old = Path.Combine(root, Old), mark = Path.Combine(root, Mark);
        var list = new List<string>();
        foreach (string f in Directory.GetFiles(files, "*", SearchOption.AllDirectories)) {
            string rel = f.Substring(files.Length + 1), at = Path.Combine(root, rel);
            if (rel.StartsWith("Game\\", StringComparison.OrdinalIgnoreCase) || rel.Equals("stilwater.ini", StringComparison.OrdinalIgnoreCase)) continue;
            if (!File.Exists(at) || new FileInfo(at).Length != new FileInfo(f).Length || Hash(at) != Hash(f)) list.Add(rel);
        }
        // this launcher goes last: until then the old one can still undo everything
        list.Sort((a, b) => (a == "Stilwater.exe").CompareTo(b == "Stilwater.exe"));
        Remove(old); Directory.CreateDirectory(old);
        File.WriteAllLines(mark, list.ConvertAll(rel => (File.Exists(Path.Combine(root, rel)) ? "=" : "+") + rel).ToArray()); // + = new in this version
        try {
            foreach (string rel in list) {
                string at = Path.Combine(root, rel), keep = Path.Combine(old, rel);
                if (File.Exists(at)) { Directory.CreateDirectory(Path.GetDirectoryName(keep)); Move(at, keep); }
                Directory.CreateDirectory(Path.GetDirectoryName(at));
                Move(Path.Combine(files, rel), at);
            }
            File.Delete(mark);
        } catch { Recover(root); throw; }
    }
    // a virus scanner may hold a new file for a moment
    static void Move(string from, string to) {
        for (int t = 0; ; t++) try { File.Move(from, to); return; }
            catch (IOException) { if (t >= 40) throw; Thread.Sleep(250); }
            catch (UnauthorizedAccessException) { if (t >= 40) throw; Thread.Sleep(250); }
    }
    /// An update that was cut off (error, power cut) is undone from "Previous version".
    static void Recover(string root) {
        string mark = Path.Combine(root, Mark), old = Path.Combine(root, Old);
        if (!File.Exists(mark)) return;
        foreach (string l in File.ReadAllLines(mark)) {
            string rel = l.Substring(1), at = Path.Combine(root, rel), keep = Path.Combine(old, rel);
            if (l[0] != '+' && !File.Exists(keep)) continue; // not replaced yet
            if (File.Exists(at)) File.Delete(at);
            if (l[0] != '+') Move(keep, at);
        }
        File.Delete(mark);
    }
    static void Remove(string dir) { if (Directory.Exists(dir)) Directory.Delete(dir, true); }
}

sealed class UpdateWindow : Form {
    public bool Done, Current; public string Error;
    readonly CancellationTokenSource stop = new CancellationTokenSource(); bool over;
    public UpdateWindow(string root) {
        Text = "Stilwater update"; ClientSize = new Size(440, 130); Font = new Font("Segoe UI", 10); FormBorderStyle = FormBorderStyle.FixedDialog; MaximizeBox = MinimizeBox = false; StartPosition = FormStartPosition.CenterScreen;
        var text = new Label { Bounds = new Rectangle(20, 18, 400, 24) }; var bar = new ProgressBar { Bounds = new Rectangle(20, 48, 400, 14) }; var cancel = new Button { Text = "Cancel", Bounds = new Rectangle(320, 80, 100, 32) };
        Controls.Add(text); Controls.Add(bar); Controls.Add(cancel);
        cancel.Click += delegate { cancel.Enabled = false; stop.Cancel(); };
        FormClosing += (s, e) => { if (!over) { e.Cancel = true; stop.Cancel(); } };
        Shown += delegate {
            new Thread(() => {
                try { Done = Updater.Run(root, (n, t) => { try { BeginInvoke((Action)(() => { bar.Value = n; text.Text = t; if (n >= 92) cancel.Enabled = false; })); } catch (InvalidOperationException) { } }, stop.Token); Current = !Done; }
                catch (OperationCanceledException) { }
                catch (Exception e) { Error = e.Message; }
                over = true; BeginInvoke((Action)Close);
            }) { IsBackground = true }.Start();
        };
    }
}
