// Test-only Credential Manager and current-user DPAPI round trip.
using System;
using System.Runtime.InteropServices;
using System.Security.Cryptography;

class Checkpoint {
    const int Missing = 41, Different = 42, Rotated = 44, Failed = 45;
    const int Generic = 1, LocalMachinePersistence = 2, NotFound = 1168;

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct Credential {
        public int Flags, Type;
        public string TargetName, Comment;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastWritten;
        public int BlobSize;
        public IntPtr Blob;
        public int Persist, AttributeCount;
        public IntPtr Attributes;
        public string TargetAlias, UserName;
    }

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CredRead(string target, int type, int flags, out IntPtr result);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CredWrite(ref Credential credential, int flags);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CredDelete(string target, int type, int flags);
    [DllImport("advapi32.dll")]
    static extern void CredFree(IntPtr credential);
    [DllImport("kernel32.dll")]
    static extern IntPtr GetCurrentProcess();
    [DllImport("kernel32.dll")]
    static extern bool TerminateProcess(IntPtr process, uint exitCode);

    static int Failure(int error) {
        Console.Error.WriteLine("Credential Manager status " + error);
        return Failed;
    }

    static int Read(string target, byte[] expected) {
        IntPtr ptr;
        if (!CredRead(target, Generic, 0, out ptr)) {
            int error = Marshal.GetLastWin32Error();
            return error == NotFound ? Missing : Failure(error);
        }
        try {
            Credential c = (Credential)Marshal.PtrToStructure(ptr, typeof(Credential));
            if (c.Persist != LocalMachinePersistence || c.BlobSize < 1 || c.BlobSize > 2560)
                return Failed;
            byte[] blob = new byte[c.BlobSize];
            Marshal.Copy(c.Blob, blob, 0, blob.Length);
            byte[] actual = ProtectedData.Unprotect(blob, null, DataProtectionScope.CurrentUser);
            if (actual.Length != expected.Length) return Failed;
            int diff = 0;
            for (int i = 0; i < expected.Length; i++) diff |= actual[i] ^ expected[i];
            return diff == 0 ? 0 : Different;
        } finally { CredFree(ptr); }
    }

    static int Run(string action, string target, byte[] value) {
        if (action == "read") return Read(target, value);
        if (action == "delete")
            return CredDelete(target, Generic, 0) ? 0 : Failure(Marshal.GetLastWin32Error());
        if (action != "create" && action != "rotate") return Failed;
        int prior = Read(target, value);
        if (prior != (action == "create" ? Missing : Different)) return Failed;
        byte[] blob = ProtectedData.Protect(value, null, DataProtectionScope.CurrentUser);
        GCHandle handle = GCHandle.Alloc(blob, GCHandleType.Pinned);
        try {
            Credential c = new Credential {
                Type = Generic, TargetName = target, UserName = "synthetic",
                Blob = handle.AddrOfPinnedObject(), BlobSize = blob.Length,
                Persist = LocalMachinePersistence
            };
            if (!CredWrite(ref c, 0)) return Failure(Marshal.GetLastWin32Error());
            if (action == "rotate") {
                TerminateProcess(GetCurrentProcess(), Rotated);
                return Failed;
            }
            return 0;
        } finally { handle.Free(); }
    }

    static int Main(string[] args) {
        if (args.Length != 3 || args[0] != "windows" || args[2].Length != 32 ||
            Environment.GetEnvironmentVariable("GITHUB_ACTIONS") != "true" ||
            Environment.GetEnvironmentVariable("ORKWORKS_PROBE_RUNNER") != "github-hosted")
            return Failed;
        try {
            var input = Console.OpenStandardInput();
            byte[] value = new System.IO.BinaryReader(input).ReadBytes(32);
            if (value.Length != 32 || input.ReadByte() != -1) return Failed;
            return Run(args[1], "OrkWorks-Erasure-Fixture-" + args[2], value);
        } catch (CryptographicException) {
            Console.Error.WriteLine("Current-user protection unavailable");
            return Failed;
        }
    }
}
