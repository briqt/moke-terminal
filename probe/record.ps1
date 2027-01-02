if (!$env:GITHUB_ACTIONS -or !$env:MEASURE -or !$env:MOKE_TEST_HOME) { throw 'Expected a temporary runner profile' }
$ErrorActionPreference='Stop'
Add-Type -ReferencedAssemblies System.Drawing,System.Core -TypeDefinition @'
using System;
using System.IO;
using System.Drawing;
using System.Drawing.Imaging;
using System.Diagnostics;
using System.Threading;
using System.Runtime.InteropServices;
public static class Recorder {
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int type);
    [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
    public static void Record(string dir) {
        SetProcessDPIAware();
        int w=Math.Min(1024,GetSystemMetrics(0)), h=Math.Min(768,GetSystemMetrics(1));
        var clock=Stopwatch.StartNew();
        using(var times=new StreamWriter(Path.Combine(dir,"frames.txt")))
        using(var image=new Bitmap(w,h,PixelFormat.Format24bppRgb))
        using(var graphics=Graphics.FromImage(image)) {
            int n=0; long next=0;
            byte[] previous=new byte[0];
            while(!File.Exists(Path.Combine(dir,"stop")) && clock.Elapsed.TotalSeconds<135) {
                long remaining=next-clock.ElapsedMilliseconds;
                if(remaining>0) Thread.Sleep((int)remaining);
                next=clock.ElapsedMilliseconds+42;
                var start=DateTime.UtcNow.Ticks;
                graphics.CopyFromScreen(0,0,0,0,image.Size,CopyPixelOperation.SourceCopy);
                string frame=n.ToString("D5")+".png";
                using(var stream=new MemoryStream()){
                    image.Save(stream,ImageFormat.Png);
                    byte[] data=stream.ToArray();
                    if(!System.Linq.Enumerable.SequenceEqual(previous,data)){
                        File.WriteAllBytes(Path.Combine(dir,frame),data);
                        previous=data;
                    }
                }
                times.WriteLine(start);
                if(++n==1) File.WriteAllText(Path.Combine(dir,"ready"),"");
            }
        }
    }
}
'@
[Recorder]::Record($env:MEASURE)
