using System;
using System.IO;

using System.Drawing;
using System.Windows.Forms;
using Microsoft.Win32;
using System.Runtime.InteropServices;
using System.Diagnostics;

[assembly: System.Reflection.AssemblyTitle("Thumbmatic")]
[assembly: System.Reflection.AssemblyProduct("Thumbmatic")]
[assembly: System.Reflection.AssemblyVersion("1.4.0.0")]
class Thumbmatic : Form {
    static readonly string LegacyRoot=Path.Combine(Path.GetDirectoryName(RootPath()),"QuickFolio");
    static string RootPath(){return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),"Thumbmatic");}
    const string Id = "{1ABA5061-731E-45F8-9ACF-E4E1981BCA86}";
    const string Classes = @"Software\Classes\";
    const string Handler = @"\ShellEx\{E357FCCD-A995-4576-B01F-234630154E96}";
    const string Settings = @"Software\Thumbmatic";
    const string Uninstall = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\Thumbmatic";
    static readonly string Root = RootPath();
    static readonly string[] Extensions = {".psd",".psb",".tif",".tiff",".cdr",".ai",".eps",".fig"};
    static readonly string VersionDir = Path.GetFileName(Path.GetDirectoryName(Application.ExecutablePath));
    static string Folder {get {return Path.Combine(Root,VersionDir);}}
    static string App {get {return Path.Combine(Folder,"Thumbmatic.exe");}}
    static string Link {get {return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Programs),"Thumbmatic.lnk");}}
    [DllImport("shell32.dll")] static extern void SHChangeNotify(int id, uint flags, IntPtr a, IntPtr b);
    static void Notify(){SHChangeNotify(0x08000000,0,IntPtr.Zero,IntPtr.Zero);}
    static string Read(string key,string name=""){
        using(var k=Registry.CurrentUser.OpenSubKey(key)){return k==null?null:k.GetValue(name) as string;}
    }
    static void Set(string key,string name,object value){
        using(var k=Registry.CurrentUser.CreateSubKey(key)){k.SetValue(name,value);}
    }
    static bool EnabledFor(string ext){return Read(Classes+ext+Handler)==Id;}
    static void Configure(string ext,bool enable){
        string key=Classes+ext+Handler;
        if(enable==EnabledFor(ext))return;
        if(enable){
            string old=Read(key);
            Set(Settings,ext,old??"");
            Set(key,"",Id);
        } else {
            string old=Read(Settings,ext);
            if(!String.IsNullOrEmpty(old))Set(key,"",old);
            else using(var k=Registry.CurrentUser.OpenSubKey(key,true)){
                if(k!=null)k.DeleteValue("",false);
            }
        }
    }
    const string RunOnce=@"Software\Microsoft\Windows\CurrentVersion\RunOnce";
    static readonly string[] Components={
        "preview_provider.dll","rust-document-preview.exe","Thumbmatic.exe","QuickFolio.exe",
        @"Ghostscript\bin\gswin64c.exe",@"Ghostscript\bin\gsdll64.dll",@"Ghostscript\doc\COPYING"
    };
    static bool PlainDirectory(string dir){
        return Directory.Exists(dir) && (File.GetAttributes(dir)&FileAttributes.ReparsePoint)==0;
    }
    static bool BuildName(string name){
        Guid id;
        return name.StartsWith("build-",StringComparison.Ordinal) &&
            Guid.TryParseExact(name.Substring(6),"N",out id);
    }
    static bool DeleteBuild(string dir){
        if(!PlainDirectory(dir) || !BuildName(Path.GetFileName(dir)))return true;
        // Keep a busy installation intact until the next sign-in.
        foreach(string component in new[]{"preview_provider.dll","rust-document-preview.exe"}){
            string target=Path.Combine(dir,component);
            if(File.Exists(target)){
                using(File.Open(target,FileMode.Open,FileAccess.ReadWrite,FileShare.None)){}
            }
        }
        // A loaded provider still needs its matching worker and resources.
        foreach(string component in Components){
            var target=Path.Combine(dir,component);
            if(component.Contains("\\") && (!PlainDirectory(Path.Combine(dir,"Ghostscript")) ||
                !PlainDirectory(Path.GetDirectoryName(target))))continue;
            try { File.Delete(target); }
            catch(IOException){return false;}
            catch(UnauthorizedAccessException){return false;}
        }
        foreach(string relative in new[]{@"Ghostscript\bin",@"Ghostscript\doc","Ghostscript",""}){
            string path=Path.Combine(dir,relative);
            if(relative!="" && !PlainDirectory(Path.Combine(dir,"Ghostscript")))continue;
            if(PlainDirectory(path) && Directory.GetFileSystemEntries(path).Length==0)Directory.Delete(path);
        }
        return true;
    }
    static void Cleanup(bool uninstall){
        if(!PlainDirectory(Root))return;
        if(!uninstall && Read(Settings,"Installed")!=VersionDir)return;
        bool retry=false;
        foreach(string parent in new[]{Root,LegacyRoot}){
            if(!PlainDirectory(parent))continue;
            foreach(string dir in Directory.GetDirectories(parent,"build-*")){
            if(!uninstall && String.Equals(Path.GetFileName(dir),Read(Settings,"Installed"),StringComparison.OrdinalIgnoreCase))continue;
            try { if(!DeleteBuild(dir))retry=true; }
            catch(IOException){retry=true;}
            catch(UnauthorizedAccessException){retry=true;}
        }
        }
        using(var key=Registry.CurrentUser.CreateSubKey(RunOnce)){
            if(retry && !uninstall)key.SetValue("ThumbmaticCleanup","\""+App+"\" /cleanup");
            else key.DeleteValue("ThumbmaticCleanup",false);
        }
    }
    static void RetireLegacyCache(){
        string cache=Path.Combine(Root,"Cache");
        if(!PlainDirectory(cache))return;
        foreach(var file in Directory.EnumerateFiles(cache,"*.png")){
            ulong hash;
            string stem=Path.GetFileNameWithoutExtension(file);
            if(stem.Length!=16 || !UInt64.TryParse(stem,System.Globalization.NumberStyles.HexNumber,
                System.Globalization.CultureInfo.InvariantCulture,out hash))continue;
            try{File.Delete(file);}catch(IOException){}catch(UnauthorizedAccessException){}
        }
    }
    static void Install(){
        if(!BuildName(VersionDir) || !String.Equals(Path.GetDirectoryName(Application.ExecutablePath),Folder,StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Run Thumbmatic setup to install the application.");
        foreach(string name in Components)if(name!="QuickFolio.exe" && !File.Exists(Path.Combine(Folder,name)))throw new FileNotFoundException(name);
        string server=Classes+@"CLSID\"+Id+@"\InprocServer32";
        const string legacy=@"Software\QuickFolio";
        bool upgrade=Read(legacy,"Installed")!=null;
        bool first=Read(Settings,"Installed")==null && !upgrade;
        if(upgrade){
            foreach(string ext in Extensions)if(Read(Settings,ext)==null)Set(Settings,ext,Read(legacy,ext)??"");
            string oldCache=Path.Combine(LegacyRoot,"Cache");
            if(PlainDirectory(LegacyRoot) && PlainDirectory(oldCache) && !Directory.Exists(Path.Combine(Root,"Cache"))){
                try{Directory.Move(oldCache,Path.Combine(Root,"Cache"));}catch(IOException){}catch(UnauthorizedAccessException){}
            }
        }
        dynamic shell=Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell"));
        dynamic shortcut=shell.CreateShortcut(Link);
        shortcut.TargetPath=App;
        shortcut.IconLocation=App+",0";
        shortcut.WorkingDirectory=Folder;
        shortcut.Save();
        Set(server,"ThreadingModel","Apartment");
        Set(Classes+@"CLSID\"+Id,"DisableProcessIsolation",1);
        foreach(var ext in Extensions)if(first || Read(Settings,ext)==null)Configure(ext,true);
        Set(Uninstall,"DisplayName","Thumbmatic");
        Set(Uninstall,"DisplayIcon",App);
        Set(Uninstall,"UninstallString","\""+App+"\" /uninstall");
        Set(Uninstall,"DisplayVersion","1.4");
        Set(server,"",Path.Combine(Folder,"preview_provider.dll"));
        Set(Settings,"Installed",VersionDir);
        Notify();
        if(upgrade){
            File.Delete(Path.Combine(Path.GetDirectoryName(Link),"QuickFolio.lnk"));
            Registry.CurrentUser.DeleteSubKeyTree(@"Software\Microsoft\Windows\CurrentVersion\Uninstall\QuickFolio",false);
            Registry.CurrentUser.DeleteSubKeyTree(legacy,false);
            using(var run=Registry.CurrentUser.CreateSubKey(RunOnce))run.DeleteValue("QuickFolioCleanup",false);
        }
        RetireLegacyCache();
        Cleanup(false);
    }

    static void Remove(){
        foreach(var ext in Extensions)Configure(ext,false);
        Registry.CurrentUser.DeleteSubKeyTree(Classes+@"CLSID\"+Id,false);
        Registry.CurrentUser.DeleteSubKeyTree(Uninstall,false);
        Registry.CurrentUser.DeleteSubKeyTree(Settings,false);
        File.Delete(Link);
        Notify();
        ClearCache();
        foreach(string name in new[]{"activity.txt","window.png"})File.Delete(Path.Combine(Root,name));
        Cleanup(true);
    }
    static void ClearCache(){
        string cache=Path.Combine(Root,"Cache");
        if(Directory.Exists(cache))foreach(var file in Directory.GetFiles(cache,"*.png")){
            if(!file.EndsWith(".draft.png"))try{File.Delete(file);}catch(IOException){}
        }
    }
    static readonly Color ink=Color.FromArgb(239,242,249), muted=Color.FromArgb(168,177,196), mint=Color.FromArgb(108,229,193);
    static readonly Color surface=Color.FromArgb(33,38,50), background=Color.FromArgb(19,23,32);
    Label state,recent,hint,cacheSize;
    DateTime nextSizeCheck;
    CheckBox psd,tiff,cdr,ai,eps,fig;
    readonly FileSystemWatcher activity=new FileSystemWatcher();
    [DllImport("user32.dll")] static extern bool ReleaseCapture();
    [DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr handle,int message,int w,int l);
    static System.Drawing.Drawing2D.GraphicsPath Rounded(Rectangle r,int radius){
        var p=new System.Drawing.Drawing2D.GraphicsPath();
        int d=radius*2;
        p.AddArc(r.Left,r.Top,d,d,180,90);
        p.AddArc(r.Right-d,r.Top,d,d,270,90);
        p.AddArc(r.Right-d,r.Bottom-d,d,d,0,90);
        p.AddArc(r.Left,r.Bottom-d,d,d,90,90);
        p.CloseFigure();
        return p;
    }
    static void Fill(Graphics g,Rectangle r,int radius,Color color){
        using(var p=Rounded(r,radius))using(var b=new SolidBrush(color))g.FillPath(b,p);
    }
    void Drag(object sender, MouseEventArgs e){
        if(e.Button==MouseButtons.Left){ReleaseCapture();SendMessage(Handle,0xA1,2,0);}
    }
    Label TextAt(string text,int x,int y,int width,int height,float size,Color color,bool bold=false){
        var label=new Label{Text=text,Left=x,Top=y,Width=width,Height=height,ForeColor=color,Font=new Font("Segoe UI",size,bold?FontStyle.Bold:FontStyle.Regular),AutoEllipsis=true,UseMnemonic=false,BackColor=Color.Transparent};
        label.MouseDown+=Drag;Controls.Add(label);return label;
    }
    class Toggle:CheckBox {
        public string Suffix;
        public string Mark;
        public Color Accent;
        public Toggle(){SetStyle(ControlStyles.UserPaint|ControlStyles.OptimizedDoubleBuffer,true);}
        protected override void OnPaint(PaintEventArgs e){
            var g=e.Graphics;
            g.SmoothingMode=System.Drawing.Drawing2D.SmoothingMode.AntiAlias;
            bool hover=ClientRectangle.Contains(PointToClient(Cursor.Position));
            g.Clear(hover?Color.FromArgb(43,49,63):surface);
            Fill(g,new Rectangle(12,8,34,32),8,Color.FromArgb(36,Accent));
            var align=TextFormatFlags.VerticalCenter|TextFormatFlags.HorizontalCenter;
            using(var markFont=new Font("Segoe UI",9,FontStyle.Bold))
                TextRenderer.DrawText(g,Mark,markFont,new Rectangle(12,8,34,32),Accent,align);
            TextRenderer.DrawText(g,Text,Font,new Rectangle(57,0,194,48),ink,TextFormatFlags.VerticalCenter);
            using(var suffixFont=new Font("Segoe UI",9))
                TextRenderer.DrawText(g,Suffix,suffixFont,new Rectangle(248,0,115,48),muted,TextFormatFlags.Right|TextFormatFlags.VerticalCenter);
            Fill(g,new Rectangle(384,13,40,22),11,Checked?mint:Color.FromArgb(91,101,122));
            using(var b=new SolidBrush(Checked?background:Color.White))g.FillEllipse(b,Checked?405:387,16,16,16);
            if(Focused && ShowFocusCues)ControlPaint.DrawFocusRectangle(g,new Rectangle(3,3,Width-6,Height-6),ink,surface);
        }
        protected override void OnMouseEnter(EventArgs e){base.OnMouseEnter(e);Invalidate();}
        protected override void OnMouseLeave(EventArgs e){base.OnMouseLeave(e);Invalidate();}
    }
    CheckBox Option(string name,string suffix,string mark,int row,string accent,bool value){
        var c=new Toggle{Text=name,Suffix=suffix,Mark=mark,Accent=ColorTranslator.FromHtml(accent),Checked=value,Top=159+row*49,Left=34,Width=440,Height=48,Font=new Font("Segoe UI",10.5f),Cursor=Cursors.Hand};
        Controls.Add(c);return c;
    }
    class RoundButton:Button {
        protected override void OnPaint(PaintEventArgs e){
            var g=e.Graphics;
            g.SmoothingMode=System.Drawing.Drawing2D.SmoothingMode.AntiAlias;
            g.Clear(background);
            var color=ClientRectangle.Contains(PointToClient(Cursor.Position))?ControlPaint.Light(BackColor,0.16f):BackColor;
            Fill(g,ClientRectangle,10,color);
            TextRenderer.DrawText(g,Text,Font,ClientRectangle,ForeColor,TextFormatFlags.VerticalCenter|TextFormatFlags.HorizontalCenter);
            if(Focused && ShowFocusCues)ControlPaint.DrawFocusRectangle(g,new Rectangle(5,5,Width-10,Height-10),ForeColor,BackColor);
        }
    }
    Button ActionButton(string text,int x,int y,int width,bool primary,EventHandler click){
        var b=new RoundButton{Left=x,Top=y,Text=text,Height=38,Width=width,FlatStyle=FlatStyle.Flat,BackColor=primary?mint:surface,ForeColor=primary?background:ink,Cursor=Cursors.Hand,Font=new Font("Segoe UI",10,FontStyle.Bold),UseVisualStyleBackColor=false};
        b.FlatAppearance.BorderSize=0;
        using(var path=Rounded(b.ClientRectangle,10))b.Region=new Region(path);
        b.Click+=click;Controls.Add(b);return b;
    }
    protected override void OnPaint(PaintEventArgs e){
        base.OnPaint(e);
        var g=e.Graphics;
        g.SmoothingMode=System.Drawing.Drawing2D.SmoothingMode.AntiAlias;
        Fill(g,new Rectangle(24,150,460,311),16,surface);
        using(var pen=new Pen(Color.FromArgb(54,61,78)))
            for(int i=1;i<6;i++)g.DrawLine(pen,46,158+49*i,460,158+49*i);
        g.DrawIcon(Icon,new Rectangle(28,20,44,44));
    }
    void UpdateStatus(){
        int count=0;
        foreach(var ext in Extensions)if(EnabledFor(ext))count++;
        bool healthy=File.Exists(Path.Combine(Folder,"rust-document-preview.exe")) &&
            File.Exists(Path.Combine(Folder,"preview_provider.dll")) &&
            Read(Classes+@"CLSID\"+Id+@"\InprocServer32")==Path.Combine(Folder,"preview_provider.dll");
        state.Text=!healthy?"Provider needs repair":count>0?"●  Enabled in File Explorer":"○  Thumbnails paused";
        state.ForeColor=!healthy?Color.LightCoral:count>0?mint:muted;
        if(DateTime.UtcNow>=nextSizeCheck){
            long bytes=0;
            var directory=new DirectoryInfo(Path.Combine(Root,"Cache"));
            try{
                if(directory.Exists)foreach(var file in directory.EnumerateFiles("*.png"))bytes+=file.Length;
                cacheSize.Text=String.Format("Cache   {0:0.0} MiB",bytes/1048576.0);
            }catch(IOException){}
            nextSizeCheck=DateTime.UtcNow.AddSeconds(10);
        }
        string log=Path.Combine(Root,"activity.txt");
        try{recent.Text=File.Exists(log)?File.ReadAllText(log):"Waiting for your first thumbnail.";}catch(IOException){}
    }
    Thumbmatic(){
        Icon=new Icon(typeof(Thumbmatic).Assembly.GetManifestResourceStream("Thumbmatic.ico"),64,64);
        Text="Thumbmatic  ·  Explorer thumbnails";
        StartPosition=FormStartPosition.CenterScreen;
        Font=new Font("Segoe UI",10);
        AutoScaleMode=AutoScaleMode.None;
        ClientSize=new Size(508,615);
        FormBorderStyle=FormBorderStyle.None;
        BackColor=background;DoubleBuffered=true;
        using(var path=Rounded(ClientRectangle,22))Region=new Region(path);
        MouseDown+=Drag;
        TextAt("Thumbmatic",78,15,280,49,21,ink,true);
        var minimize=ActionButton("–",392,20,38,false,delegate{WindowState=FormWindowState.Minimized;});
        minimize.AccessibleName="Minimize";
        var close=ActionButton("×",441,20,38,false,delegate{Close();});
        close.AccessibleName="Close";
        CancelButton=close;
        state=TextAt("",28,72,450,25,11,mint,true);
        hint=TextAt("Explorer loads thumbnails even when this window is closed.",28,102,458,40,10,muted);
        psd=Option("Photoshop","PSD / PSB","Ps",0,"#71BEFF",EnabledFor(".psd")||EnabledFor(".psb"));
        ai=Option("Illustrator","AI","Ai",1,"#FFB65F",EnabledFor(".ai"));
        cdr=Option("CorelDRAW","CDR","Cd",2,"#9AE086",EnabledFor(".cdr"));
        fig=Option("Figma","FIG","Fi",3,"#C4A2FF",EnabledFor(".fig"));
        eps=Option("PostScript","EPS","Ep",4,"#F49AA2",EnabledFor(".eps"));
        tiff=Option("TIFF images","TIF / TIFF","Ti",5,"#76DDDE",EnabledFor(".tif")||EnabledFor(".tiff"));
        TextAt("Latest activity",28,479,225,24,10,muted,true);
        cacheSize=TextAt("",258,479,221,24,10,muted);
        cacheSize.TextAlign=ContentAlignment.TopRight;
        recent=TextAt("",28,504,455,42,10,ink);
        ActionButton("Clear cache",28,552,140,false,delegate{ClearCache();nextSizeCheck=DateTime.MinValue;UpdateStatus();hint.Text="Local previews cleared. Windows manages its own cache.";});
        var apply=ActionButton("Apply settings",310,552,170,true,delegate{
            Configure(".psd",psd.Checked);Configure(".psb",psd.Checked);
            Configure(".tif",tiff.Checked);Configure(".tiff",tiff.Checked);
            Configure(".cdr",cdr.Checked);Configure(".ai",ai.Checked);
            Configure(".eps",eps.Checked);Configure(".fig",fig.Checked);
            Notify();UpdateStatus();hint.Text="Settings saved. Reopen your folder in Large icons view.";
        });
        AcceptButton=apply;
        UpdateStatus();
        Shown+=delegate{
            activity.Path=Root;
            activity.Filter="activity.txt";
            activity.SynchronizingObject=this;
            activity.Changed+=delegate{if(WindowState!=FormWindowState.Minimized)UpdateStatus();};
            activity.EnableRaisingEvents=true;
        };
        Activated+=delegate{nextSizeCheck=DateTime.MinValue;UpdateStatus();};
        FormClosed+=delegate{activity.Dispose();};
    }

    [STAThread] static void Main(string[] args){
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        try{
            string mode=args.Length==0?"":args[0];
            if(mode=="/register"){Install();return;}
            if(Read(Settings,"Installed")!=VersionDir)return;
            if(mode=="/uninstall"){Remove();return;}
            if(mode=="/cleanup"){Cleanup(false);return;}
            if(Read(RunOnce,"ThumbmaticCleanup")!=null)Cleanup(false);
            if(args.Length>0 && args[0]=="/test"){
                bool wasOn=EnabledFor(".psd");
                Configure(".psd",!wasOn);
                if(EnabledFor(".psd")==wasOn)throw new Exception("Toggle failed");
                Configure(".psd",wasOn);
                using(var form=new Thumbmatic()){
                    form.Show();Application.DoEvents();
                    using(var image=new Bitmap(form.Width,form.Height)){form.DrawToBitmap(image,new Rectangle(0,0,form.Width,form.Height));image.Save(Path.Combine(Root,"window.png"));}
                }
                return;
            }
            Application.Run(new Thumbmatic());
        }catch(Exception e){Environment.ExitCode=1;MessageBox.Show(e.Message,"Thumbmatic",MessageBoxButtons.OK,MessageBoxIcon.Error);}
    }
}


