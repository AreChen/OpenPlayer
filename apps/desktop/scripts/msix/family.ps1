param([string]$IdentityName, [string]$Publisher)

# Ask the same Windows API family that identifies an installed app. This
# resolves the publisher ID without installing the package or a certificate.
if (!('OpenPlayer.Msix.Family' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;

namespace OpenPlayer.Msix {
    public static class Family {
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        private struct PackageId {
            public uint reserved, architecture;
            public ulong version;
            public string name, publisher, resourceId, publisherId;
        }

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
        private static extern int PackageFamilyNameFromId(
            ref PackageId id, ref uint count, StringBuilder output);

        public static string Resolve(string name, string publisher) {
            var id = new PackageId { name = name, publisher = publisher };
            uint count = 128;
            var result = new StringBuilder((int)count);
            int status = PackageFamilyNameFromId(ref id, ref count, result);
            if (status != 0) throw new Win32Exception(status);
            return result.ToString();
        }
    }
}
'@
}
[OpenPlayer.Msix.Family]::Resolve($IdentityName, $Publisher)
