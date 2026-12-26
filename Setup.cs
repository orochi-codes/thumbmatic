using System;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Threading;
using System.Windows.Forms;

[assembly: AssemblyTitle("Thumbmatic Setup")]
[assembly: AssemblyProduct("Thumbmatic")]
[assembly: AssemblyVersion("1.4.0.0")]
static class Setup {
    [STAThread]
    static int Main(string[] args) {
        try {
            using(var mutex=new Mutex(false,@"Local\ThumbmaticSetup")) {
                try { if(!mutex.WaitOne(TimeSpan.FromSeconds(30)))throw new IOException("An update is in progress."); }
                catch(AbandonedMutexException) {}
                try { return Install(args); }
                finally { mutex.ReleaseMutex(); }
            }
        } catch(Exception error) {
            MessageBox.Show(error.Message,"Thumbmatic setup",MessageBoxButtons.OK,MessageBoxIcon.Error);
            return 1;
        }
    }

    static int Install(string[] args) {
        string root=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),"Thumbmatic");
        var assembly=Assembly.GetExecutingAssembly();
        string folder=Path.Combine(root,"build-"+assembly.ManifestModule.ModuleVersionId.ToString("N"));
        Directory.CreateDirectory(root);
        string stage=Path.Combine(root,"stage-"+Guid.NewGuid().ToString("N"));
        using(var stream=assembly.GetManifestResourceStream("payload"))
        using(var zip=new ZipArchive(stream,ZipArchiveMode.Read)) {
            bool complete=Directory.Exists(folder);
            foreach(var entry in zip.Entries) {
                string target=Path.GetFullPath(Path.Combine(folder,entry.FullName));
                if(!target.StartsWith(folder+Path.DirectorySeparatorChar,StringComparison.OrdinalIgnoreCase))
                    throw new InvalidDataException("Invalid package path.");
                if(!File.Exists(target) || new FileInfo(target).Length!=entry.Length)complete=false;
            }
            if(!complete) {
                // Publish the whole package together. A repair never overwrites a loaded DLL.
                if(Directory.Exists(folder))folder=Path.Combine(root,"build-"+Guid.NewGuid().ToString("N"));
                try {
                    foreach(var entry in zip.Entries) {
                        string target=Path.Combine(stage,entry.FullName);
                        Directory.CreateDirectory(Path.GetDirectoryName(target));
                        using(var input=entry.Open())
                        using(var output=new FileStream(target,FileMode.CreateNew,FileAccess.Write))input.CopyTo(output);
                        if(new FileInfo(target).Length!=entry.Length)throw new InvalidDataException("Incomplete package.");
                    }
                    Directory.Move(stage,folder);
                } finally {
                    if(Directory.Exists(stage))Directory.Delete(stage,true);
                }
            }
        }
        string app=Path.Combine(folder,"Thumbmatic.exe");
        using(var registration=Process.Start(app,"/register")) {
            registration.WaitForExit();
            if(registration.ExitCode!=0)return registration.ExitCode;
        }
        if(args.Length==0 || args[0]!="/quiet")Process.Start(app);
        return 0;
    }
}
