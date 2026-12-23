// Local UI Automation fixture. It has no store, download or filesystem actions.
using System;
using System.Windows.Forms;

class InstallerQA {
    [STAThread]
    static void Main(string[] args) {
        if (args.Length != 0) return;
        var form = new Form { Text = "Instalar - Demo Playbox", Width = 380, Height = 240 };
        var first = new RadioButton { Text = @"C:\Games", Width = 300, Top = 10, Checked = true };
        var second = new RadioButton { Text = @"D:\Juegos", Width = 300, Top = 50 };
        var install = new Button { Text = "Instalar", Width = 180, Top = 105 };
        install.Click += (s,e) => {
            Environment.ExitCode = second.Checked ? 42 : 41;
            form.Close();
        };
        form.Controls.AddRange(new Control[] { first, second, install });
        var timer = new Timer { Interval = 24000 };
        timer.Tick += (s,e) => form.Close();
        timer.Start();
        Application.Run(form);
    }
}
