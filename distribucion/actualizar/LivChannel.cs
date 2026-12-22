// Liv: instalación por usuario y canal de versiones firmado. .NET Framework 4.8.
using System;
using System.IO;
using System.Text;
using System.Linq;
using System.Net;
using System.Diagnostics;
using System.Reflection;
using System.Security.Cryptography;
using System.IO.Compression;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;
using System.Drawing;

internal static class LivChannel {
    const string Repo="https://github.com/sooyaashiro/liv/releases/";
    const string Engine="https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/";
    const int Limit=200*1024*1024;
    static readonly string[] Media={"avcodec-62.dll","avdevice-62.dll","avfilter-11.dll",
        "avformat-62.dll","avutil-60.dll","swresample-6.dll","swscale-9.dll","ffmpeg.exe"};
    static string Root=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),"Programs","Liv");
    static string Home(string name){return Path.Combine(Root,name);}
    static string Self=Assembly.GetExecutingAssembly().Location;
    static string App(Version version){return Home(@"versions\"+version+@"\liv.exe");}
    static string Tmp(){return Home(".new-"+Guid.NewGuid().ToString("N"));}
    static void Cleanup(string path){
        var dir=new DirectoryInfo(path);
        if(!dir.Exists || dir.Parent==null || dir.Parent.FullName!=Path.GetFullPath(Root) ||
            !Regex.IsMatch(dir.Name,@"^\.new-[a-f0-9]{32}$") || (dir.Attributes & FileAttributes.ReparsePoint)!=0)return;
        try{dir.Delete(true);}catch(IOException){}catch(UnauthorizedAccessException){}
    }
    static bool Auto {get{return File.Exists(Home("automatic"));}}
    static void Require(bool condition,string error){if(!condition)throw new InvalidDataException(error);}
    static Stream Resource(string name){return Assembly.GetExecutingAssembly().GetManifestResourceStream(name);}
    static byte[] Embedded(string name){
        using(var input=Resource(name))using(var buffer=new MemoryStream()){input.CopyTo(buffer);return buffer.ToArray();}
    }
    static string Hash(Stream input){
        using(var hash=SHA256.Create()){return BitConverter.ToString(hash.ComputeHash(input)).Replace("-","").ToLowerInvariant();}
    }
    static string HashFile(string file){using(var input=File.OpenRead(file)){return Hash(input);}}
    sealed class Release {
        public Version Number;
        public string Package,EnginePath,EngineHash;
        public byte[] Envelope;
    }
    static Release Verify(byte[] data){
        Require(data.Length>0 && data.Length<=8192,"Tamaño del anuncio incorrecto.");
        string[] parts=Encoding.ASCII.GetString(data).TrimEnd('\n').Split('.');
        Require(parts.Length==2,"Anuncio no válido.");
        var body=Convert.FromBase64String(parts[0]);
        var signature=Convert.FromBase64String(parts[1]);
        using(var rsa=new RSACng()){
            rsa.ImportParameters(new RSAParameters{
                Modulus=Convert.FromBase64String(Encoding.ASCII.GetString(Embedded("key"))),
                Exponent=new byte[]{1,0,1}});
            Require(rsa.VerifyData(body,signature,HashAlgorithmName.SHA256,RSASignaturePadding.Pkcs1),
                "No se reconoce la firma de esta versión.");
        }
        var f=Encoding.ASCII.GetString(body).Split('\n');
        Require(f.Length==5 && f[0]=="sooyaashiro/liv:stable:windows-x64:1","Canal incorrecto.");
        Require(Regex.IsMatch(f[1],@"^\d{1,5}\.\d{1,5}\.\d{1,5}$") && new Version(f[1]).ToString()==f[1],
            "Versión incorrecta.");
        Require(Regex.IsMatch(f[2],@"^[a-f0-9]{64}$") && Regex.IsMatch(f[4],@"^[a-f0-9]{64}$"),"Huella incorrecta.");
        Require(Regex.IsMatch(f[3],@"^autobuild-[0-9-]+/ffmpeg-[a-zA-Z0-9.\-]+-win64-gpl-shared-[0-9.]+\.zip$"),
            "Origen de FFmpeg no permitido.");
        return new Release{Number=new Version(f[1]),Package=f[2],EnginePath=f[3],EngineHash=f[4],Envelope=data};
    }
    static void Atomic(string path,byte[] data){
        var file=Tmp();
        try{
            using(var w=new FileStream(file,FileMode.CreateNew,FileAccess.Write,FileShare.None)){w.Write(data,0,data.Length);w.Flush(true);}
            if(File.Exists(path))File.Replace(file,path,null);else File.Move(file,path);
        }finally{if(File.Exists(file))File.Delete(file);}
    }
    static void Download(string url,Stream output,int max){
        var u=new Uri(url);
        for(int i=0;i<6;i++){
            Require(u.Scheme=="https" && u.IsDefaultPort && u.UserInfo.Length==0 &&
                (u.Host=="github.com" || u.Host=="release-assets.githubusercontent.com" ||
                 u.Host=="objects.githubusercontent.com" || u.Host=="github-releases.githubusercontent.com"),
                 "Se rechazó una redirección fuera de GitHub.");
            var req=(HttpWebRequest)WebRequest.Create(u);
            req.AllowAutoRedirect=false;req.UserAgent="Liv-Channel/1.0";req.Timeout=25000;req.ReadWriteTimeout=45000;
            req.CachePolicy=new System.Net.Cache.RequestCachePolicy(System.Net.Cache.RequestCacheLevel.NoCacheNoStore);
            using(var res=(HttpWebResponse)req.GetResponse()){
                if((int)res.StatusCode>=300 && (int)res.StatusCode<400){u=new Uri(u,res.Headers["Location"]);continue;}
                Require(res.StatusCode==HttpStatusCode.OK && res.ContentLength<=max,"Respuesta inesperada.");
                using(var s=res.GetResponseStream()){
                    byte[] buf=new byte[65536];int got,total=0;
                    while((got=s.Read(buf,0,buf.Length))>0){
                        total+=got;Require(total<=max,"Descarga demasiado grande.");
                        output.Write(buf,0,got);
                    }
                    Require(total>0 && (res.ContentLength<0 || total==res.ContentLength),"Descarga incompleta.");
                }
                return;
            }
        }
        throw new IOException("Demasiadas redirecciones.");
    }
    static Release Latest(){
#if TEST
        if(File.Exists(Home("test.feed")))return Verify(File.ReadAllBytes(Home("test.feed")));
#endif
        using(var b=new MemoryStream()){Download(Repo+"latest/download/Liv.channel",b,8192);return Verify(b.ToArray());}
    }
    static void Extract(string zip,string digest,string into,bool media){
        using(var stream=File.OpenRead(zip)){
            Require(Hash(stream)==digest,"La descarga no coincide con la huella firmada.");
            stream.Position=0;
            using(var z=new ZipArchive(stream,ZipArchiveMode.Read)){
                long budget=600L*1024*1024;
                Require(z.Entries.Count<6000,"Demasiados archivos.");
                foreach(var entry in z.Entries){
                    if(entry.Name=="")continue;
                    string relative=entry.FullName;
                    if(media){
                        if(!Media.Contains(entry.Name) || !relative.EndsWith("/bin/"+entry.Name,StringComparison.Ordinal))continue;
                        relative=entry.Name;
                    }
                    Require(!relative.Contains("\\") && !relative.Contains(":") && !relative.Split('/').Any(
                        part=>part.Length==0 || part.EndsWith(".") || part.EndsWith(" ") || part.IndexOfAny(Path.GetInvalidFileNameChars())>=0),
                        "Ruta de archivo no válida.");
                    var dest=Path.GetFullPath(Path.Combine(into,relative));
                    Require(dest.StartsWith(into+"\\",StringComparison.OrdinalIgnoreCase),"Ruta fuera del paquete.");
                    Directory.CreateDirectory(Path.GetDirectoryName(dest));
                    Require(entry.Length<=budget && entry.Length>=0,"Archivo demasiado grande.");
                    using(var r=entry.Open())using(var w=new FileStream(dest,FileMode.CreateNew,FileAccess.Write,FileShare.None)){
                        var buf=new byte[65536];int got;
                        while((got=r.Read(buf,0,buf.Length))>0){
                            budget-=got;Require(budget>=0,"Límite de extracción superado.");w.Write(buf,0,got);
                        }
                        Require(w.Length==entry.Length,"Archivo truncado.");
                    }
                }
            }
        }
    }
    static void Fetch(string url,string path){
        using(var file=new FileStream(path,FileMode.CreateNew,FileAccess.Write,FileShare.None))Download(url,file,Limit);
    }
    // Sólo lo activa el instalador abierto por la persona. Permite cambiar la clave del canal
    // y reponer una instalación dañada. El canal automático nunca pasa por aquí.
    static bool Repairing;
    static Release Current(){
        if(!File.Exists(Home("active")))return null;
        try{return Verify(File.ReadAllBytes(Home("active")));}
        catch(Exception){if(Repairing)return null;throw;}
    }
    static readonly string[] Needed=Media.Concat(new[]{"liv.exe",@"Herramientas\LivTools.exe","Guia-Liv.md"}).ToArray();
    static bool Complete(Release r){
        var dir=Path.GetDirectoryName(App(r.Number));
        return Needed.All(f=>File.Exists(Path.Combine(dir,f)));
    }
    // Con update.lock tomado. Conserva la versión activa y la anterior; una que esté abierta se deja para otro día.
    static void Sweep(){
        try{
            var now=Current();
            if(now==null)return;
            var keep=new System.Collections.Generic.HashSet<string>{now.Number.ToString()};
            try{if(File.Exists(Home("previous")))keep.Add(Verify(File.ReadAllBytes(Home("previous"))).Number.ToString());}
            catch(Exception){}
            foreach(var d in Directory.GetDirectories(Root,".new-*"))Cleanup(d);
            if(Directory.Exists(Home("versions")))foreach(var d in Directory.GetDirectories(Home("versions"))){
                var name=Path.GetFileName(d);
                if(keep.Contains(name)||!Regex.IsMatch(name,@"^\d+\.\d+\.\d+(\.interrumpido-[a-f0-9]{32})?$"))continue;
                var t=Tmp();
                // Windows deja mover la carpeta de un programa abierto, pero no escribir en su ejecutable.
                try{
                    foreach(var exe in Directory.GetFiles(d,"*.exe",SearchOption.AllDirectories))
                        using(File.Open(exe,FileMode.Open,FileAccess.ReadWrite,FileShare.None)){}
                    Directory.Move(d,t);
                }catch(IOException){continue;}catch(UnauthorizedAccessException){continue;}
                Cleanup(t);
            }
            foreach(var f in Directory.GetFiles(Root,"motor-*.zip"))
                if(Regex.IsMatch(Path.GetFileName(f),@"^motor-[a-f0-9]{64}\.zip$") && Path.GetFileName(f)!="motor-"+now.EngineHash+".zip")
                    try{File.Delete(f);}catch(IOException){}catch(UnauthorizedAccessException){}
        }catch(IOException){}catch(UnauthorizedAccessException){}
    }
    static void Stage(Release next,string package,string engine){
        var old=Current();
        Require(old==null || next.Number>old.Number || Repairing && !Complete(old),"Se bloqueó la reinstalación o el retroceso de versión.");
        var temp=Tmp();
        Directory.CreateDirectory(temp);
        try{
            Extract(package,next.Package,temp,false);
            Extract(engine,next.EngineHash,temp,true);
            foreach(var f in Needed)
                Require(File.Exists(Path.Combine(temp,f)),"Falta "+f);
            Require(FileVersionInfo.GetVersionInfo(Path.Combine(temp,"liv.exe")).FileVersion==next.Number.ToString(),
                "La versión del ejecutable no coincide.");
            string dest=Path.GetDirectoryName(App(next.Number));
            Directory.CreateDirectory(Home("versions"));
            if(Directory.Exists(dest))Directory.Move(dest,dest+".interrumpido-"+Guid.NewGuid().ToString("N"));
            Directory.Move(temp,dest);
            if(old!=null && old.Number<next.Number)Atomic(Home("previous"),old.Envelope);
            Atomic(Home("active"),next.Envelope);
        }finally{Cleanup(temp);}
    }
    static void Install(Release next,Action<string> status){
        var dir=Tmp();
        Directory.CreateDirectory(dir);
        try{
            var app=Path.Combine(dir,"liv.zip");
            var engine=Home("motor-"+next.EngineHash+".zip");
            var built=Verify(Embedded("baseline"));
            status("Verificando Liv "+next.Number+"…");
            if(next.Package==built.Package){
                using(var input=Resource("payload"))using(var output=File.Create(app)){input.CopyTo(output);}
            }else Fetch(Repo+"download/v"+next.Number+"/Liv-win-x64.zip",app);
            Require(HashFile(app)==next.Package,"El paquete de Liv no coincide con la firma.");
            if(!File.Exists(engine)||HashFile(engine)!=next.EngineHash){
                status("Descargando FFmpeg desde GitHub…");
                var ff=Path.Combine(dir,"motor.zip");
                Fetch(Engine+next.EnginePath,ff);
                Require(HashFile(ff)==next.EngineHash,"FFmpeg no coincide con la firma.");
                if(File.Exists(engine))File.Replace(ff,engine,null);else File.Move(ff,engine);
            }
            status("Comprobando archivos e instalando…");
            Stage(next,app,engine);
        }finally{Cleanup(dir);}
    }
    static void Check(bool manual){
        if(!manual && (!Auto||File.GetLastWriteTimeUtc(Home("checked"))>DateTime.UtcNow.AddHours(-24)))return;
        using(var guard=File.Open(Home("update.lock"),FileMode.OpenOrCreate,FileAccess.ReadWrite,FileShare.None)){
            if(!manual)Atomic(Home("checked"),new byte[]{1});
            var next=Latest();
            var old=Current();
            Require(old!=null && next.Number>=old.Number,"El canal ofrece una versión anterior.");
            if(next.Number>old.Number){
                Install(next,delegate{});
                if(manual)MessageBox.Show("Liv "+next.Number+" se abrirá en el próximo inicio.","Liv");
            }else if(manual)MessageBox.Show("Ya tienes Liv "+old.Number+".","Liv");
            Sweep();
            Atomic(Home("checked"),new byte[]{1});
            if(File.Exists(Home("last-error.txt")))File.Delete(Home("last-error.txt"));
        }
    }
    static void Shortcuts(){
        var type=Type.GetTypeFromProgID("WScript.Shell",true);
        dynamic shell=Activator.CreateInstance(type);
        foreach(var dest in new[]{Environment.SpecialFolder.DesktopDirectory,Environment.SpecialFolder.Programs}){
            var folder=Environment.GetFolderPath(dest);
            if(String.IsNullOrWhiteSpace(folder))continue;
            var path=Path.Combine(folder,"Liv.lnk");
            if(File.Exists(path)){
                dynamic old=shell.CreateShortcut(path);
                if(!String.Equals((string)old.TargetPath,Home("Liv.exe"),StringComparison.OrdinalIgnoreCase))
                    path=Path.Combine(folder,"Liv (actualizable).lnk");
            }
            dynamic link=shell.CreateShortcut(path);
            if(File.Exists(path)&&!String.Equals((string)link.TargetPath,Home("Liv.exe"),StringComparison.OrdinalIgnoreCase))continue;
            link.TargetPath=Home("Liv.exe");link.WorkingDirectory=Root;link.IconLocation=Home("Liv.exe")+",0";link.Save();
        }
    }
    static void RunApp(string[] args){
        var current=Current();
        Require(current!=null && current.Number>=Verify(Embedded("baseline")).Number,"Instalación incompleta o anterior al instalador.");
        var exe=App(current.Number);
        Require(File.Exists(exe),"No se encontró la versión activa.");
        string pass=String.Join(" ",args.Where(x=>!x.StartsWith("--") && !x.Contains("\"") && (File.Exists(x)||Directory.Exists(x)))
            .Select(x=>"\""+Path.GetFullPath(x).TrimEnd('\\')+"\""));
        Process.Start(new ProcessStartInfo(exe,pass){WorkingDirectory=Path.GetDirectoryName(exe),UseShellExecute=false});
    }
    static void SetAuto(bool value){
        if(value)Atomic(Home("automatic"),new byte[]{1});else File.Delete(Home("automatic"));
    }
    static void Window(bool setup){
        var baseline=Verify(Embedded("baseline"));
        using(var form=new Form()){
            form.Text=setup?"Instalar Liv":"Actualizaciones de Liv";
            form.StartPosition=FormStartPosition.CenterScreen;form.ClientSize=new Size(514,300);
            form.Font=new Font("Segoe UI",10);form.MaximizeBox=false;form.FormBorderStyle=FormBorderStyle.FixedDialog;
            form.Icon=Icon.ExtractAssociatedIcon(Self);
            var title=new Label{Text="Liv   "+(setup?baseline.Number:Current().Number),Font=new Font("Segoe UI",18,FontStyle.Bold),AutoSize=true,Left=20,Top=14};
            var detail=new Label{Left=24,Top=62,Width=468,Height=70,Text=setup?
                "Se instalará en tu cuenta de Windows. Se descargará FFmpeg (GPLv3, unos 91 MB) desde GitHub. Las descargas se verifican antes de usarse.":
                "Liv comprueba la firma y prepara cada versión en una carpeta independiente. El cambio se aplica al abrir Liv de nuevo."};
            var opt=new CheckBox{Left=24,Top=134,Width=475,Height=38,Checked=setup?(!File.Exists(Home("active"))||Auto):Auto,
                Text="Buscar e instalar actualizaciones al abrir Liv, una vez al día"};
            var status=new Label{Left=24,Top=182,Width=470,Height=52,Text=setup?Root:"Puedes desactivar las consultas automáticas en cualquier momento."};
            var button=new Button{Left=272,Top=240,Width=218,Height=40,Text=setup?"Instalar y abrir":"Buscar ahora"};
            var cancel=new Button{Left=24,Top=240,Width=128,Height=40,Text=setup?"Cancelar":"Cerrar"};
            form.Controls.AddRange(new Control[]{title,detail,opt,status,button,cancel});
            cancel.Click+=(s,e)=>form.Close();
            form.FormClosing+=(s,e)=>{e.Cancel=!button.Enabled;};
            if(!setup)opt.CheckedChanged+=(s,e)=>{try{SetAuto(opt.Checked);}catch(Exception ex){status.Text=ex.Message;}};
            button.Click+=async delegate {
                button.Enabled=opt.Enabled=cancel.Enabled=false;
                bool enabled=opt.Checked;
                try{
                    status.Text="Comprobando…";
                    if(setup){
                        Directory.CreateDirectory(Root);
                        await Task.Run(delegate{
                            using(var guard=File.Open(Home("update.lock"),FileMode.OpenOrCreate,FileAccess.ReadWrite,FileShare.None)){
                                Repairing=true;
                                var prior=Current();
                                bool install=prior==null || baseline.Number>prior.Number || !Complete(prior);
                                if(install)
                                    Install(baseline,msg=>form.Invoke(new Action(()=>status.Text=msg)));
                                if(install || prior.Number<=baseline.Number || !File.Exists(Home("Liv.exe")))
                                    Atomic(Home("Liv.exe"),File.ReadAllBytes(Self));
                                SetAuto(enabled);
                            }
                        });
#if !TEST
                        Shortcuts();
                        Process.Start(new ProcessStartInfo(Home("Liv.exe")){WorkingDirectory=Root,UseShellExecute=false});
#endif
                    }else await Task.Run(()=>Check(true));
                    button.Enabled=true;
                    form.Close();
                }catch(Exception ex){
                    var cause=ex.GetBaseException();
                    status.Text=cause is WebException ? "No se pudo contactar con el canal oficial. Comprueba la conexión y vuelve a intentarlo." : "No se completó la operación. "+cause.Message;
                    button.Enabled=opt.Enabled=cancel.Enabled=true;
                }
            };
#if TEST
            // Guarda cómo se ve la ventana y pulsa el botón principal.
            form.Shown+=async delegate{
                await Task.Delay(400);
                using(var b=new Bitmap(form.Width,form.Height)){form.DrawToBitmap(b,new Rectangle(0,0,b.Width,b.Height));b.Save(Home(setup?"instalar.png":"actualizar.png"));}
                button.PerformClick();
            };
#endif
            Application.Run(form);
        }
    }
#if TEST
    static int Test(string[] args){
        Root=Path.GetFullPath(args[0]);Directory.CreateDirectory(Root);
        if(args[1]=="check"){SetAuto(true);Check(false);return 0;}
        if(args[1]=="fetch"){Fetch(Engine+Verify(Embedded("baseline")).EnginePath,args[2]);return 0;}
        if(args[1]=="open"){RunApp(new string[0]);return 0;}
        if(args[1]=="verify"){Verify(File.ReadAllBytes(args[2]));return 0;}
        if(args[1]=="install"){Install(Verify(Embedded("baseline")),Console.WriteLine);return 0;}
        if(args[1]=="window"){Application.EnableVisualStyles();Window(true);return File.Exists(Home("active"))&&File.Exists(Home("Liv.exe"))?0:1;}
        if(args[1]=="setup"){Repairing=true;Install(Verify(Embedded("baseline")),Console.WriteLine);return 0;}
        if(args[1]=="stage"){Stage(Verify(File.ReadAllBytes(args[2])),args[3],args[4]);return 0;}
        throw new Exception("Prueba desconocida");
    }
#endif
    [STAThread]
    static int Main(string[] args){
        try{
            ServicePointManager.SecurityProtocol=SecurityProtocolType.Tls12;
#if TEST
            return Test(args);
#else
            Application.EnableVisualStyles();
            if(!String.Equals(Self,Home("Liv.exe"),StringComparison.OrdinalIgnoreCase)){Window(true);return 0;}
            if(args.Length==1 && args[0]=="--updates"){Window(false);return 0;}
            RunApp(args);
            try{Check(false);}
            catch(Exception ex){
                try{Atomic(Home("last-error.txt"),Encoding.UTF8.GetBytes(DateTime.UtcNow.ToString("u")+" "+ex.GetType().Name));}
                catch(IOException){}
            }
            return 0;
#endif
        }catch(Exception e){
#if TEST
            Console.Error.WriteLine(e.ToString());
#else
            MessageBox.Show(e.Message,"Liv",MessageBoxButtons.OK,MessageBoxIcon.Warning);
#endif
            return 1;
        }
    }
}
