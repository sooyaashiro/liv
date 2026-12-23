#Requires -Version 7
# Crea la clave que firma las actualizaciones de Liv, con copia cifrada, o la restaura desde esa copia.
#   pwsh -File Clave.ps1 -Crear -Copia <carpeta nueva>     deja la copia y un zip en esa carpeta
#   pwsh -File Clave.ps1 -Restaurar                        usa la copia que está junto a este archivo
# La contraseña se pide en una ventana. No se guarda ni se muestra. -Contrasena es para los ensayos.
[CmdletBinding()]
param(
    [switch]$Crear,
    [switch]$Restaurar,
    [string]$Copia=$PSScriptRoot,
    [string]$Nombre='Liv.GitHub.Updates.v2',
    [securestring]$Contrasena
)
$ErrorActionPreference='Stop'
if($Crear -eq $Restaurar){throw 'Indica -Crear o -Restaurar'}
$minimo=14
$alg=[Security.Cryptography.HashAlgorithmName]::SHA256
$pad=[Security.Cryptography.RSASignaturePadding]::Pkcs1

function Read-Secret([bool]$doble){
    Add-Type -AssemblyName System.Windows.Forms,System.Drawing
    [Windows.Forms.Application]::EnableVisualStyles()
    $f=[Windows.Forms.Form]@{Text='Clave de firma de Liv';ClientSize='470,270';StartPosition='CenterScreen';FormBorderStyle='FixedDialog';MaximizeBox=$false;MinimizeBox=$false;TopMost=$true;Font=[Drawing.Font]::new('Segoe UI',10)}
    $texto=if($doble){"Elige una contraseña para la copia ($minimo caracteres o más; valen varias palabras). Apúntala fuera de Drive: sin ella la copia no sirve y no se puede recuperar."}else{'Escribe la contraseña de la copia.'}
    $f.Controls.Add([Windows.Forms.Label]@{Text=$texto;Left=20;Top=14;Width=430;Height=66})
    $a=[Windows.Forms.TextBox]@{Left=20;Top=86;Width=430;UseSystemPasswordChar=$true}
    $b=[Windows.Forms.TextBox]@{Left=20;Top=122;Width=430;UseSystemPasswordChar=$true;Visible=$doble;PlaceholderText='Repítela'}
    $ver=[Windows.Forms.CheckBox]@{Text='Mostrar';Left=20;Top=156;Width=100}
    $ver.add_CheckedChanged({$a.UseSystemPasswordChar=$b.UseSystemPasswordChar=-not $ver.Checked})
    $aviso=[Windows.Forms.Label]@{Left=20;Top=188;Width=430;Height=24;ForeColor='Firebrick'}
    $ok=[Windows.Forms.Button]@{Text='Aceptar';Left=240;Top=222;Width=100;Height=34}
    $no=[Windows.Forms.Button]@{Text='Cancelar';Left=350;Top=222;Width=100;Height=34;DialogResult='Cancel'}
    $ok.add_Click({
        if($doble -and $a.Text.Trim().Length -lt $minimo){$aviso.Text="Usa al menos $minimo caracteres."}
        elseif($doble -and $a.Text -cne $b.Text){$aviso.Text='Las dos no coinciden.'}
        elseif($a.Text.Length){$f.DialogResult='OK'}
    })
    $f.Controls.AddRange(@($a,$b,$ver,$aviso,$ok,$no));$f.AcceptButton=$ok;$f.CancelButton=$no
    $f.add_Shown({$f.Activate();[void]$a.Focus()})
    try{
        if($f.ShowDialog() -ne 'OK'){throw 'Cancelado. No se ha cambiado nada.'}
        return ConvertTo-SecureString $a.Text -AsPlainText -Force
    }finally{$f.Dispose()}
}
function Read-Backup([string]$pem,[string]$clave){
    $r=[Security.Cryptography.RSA]::Create()
    try{$r.ImportFromEncryptedPem([IO.File]::ReadAllText($pem),$clave)}catch{$r.Dispose();throw 'La contraseña no es correcta o la copia está dañada.'}
    return $r
}
# Guarda la clave en la cuenta de Windows sin permiso para volver a exportarla.
function Save-Key($rsa){
    $p=$rsa.ExportParameters($true)
    $blob=[Collections.Generic.List[byte]]::new()
    foreach($n in 0x32415352,$rsa.KeySize,$p.Exponent.Length,$p.Modulus.Length,$p.P.Length,$p.Q.Length){$blob.AddRange([BitConverter]::GetBytes([int]$n))}
    foreach($x in $p.Exponent,$p.Modulus,$p.P,$p.Q){$blob.AddRange([byte[]]$x)}
    $c=[Security.Cryptography.CngKeyCreationParameters]::new()
    $c.ExportPolicy='None';$c.KeyUsage='Signing'
    $c.Parameters.Add([Security.Cryptography.CngProperty]::new('RSAPRIVATEBLOB',$blob.ToArray(),'None'))
    [Security.Cryptography.CngKey]::Create([Security.Cryptography.CngAlgorithm]::Rsa,$Nombre,$c).Dispose()
}
# Lo que firma la copia lo reconoce la clave guardada, y al revés.
function Test-Pair($rsa){
    $k=[Security.Cryptography.CngKey]::Open($Nombre);$w=[Security.Cryptography.RSACng]::new($k)
    try{
        $d=[Security.Cryptography.RandomNumberGenerator]::GetBytes(64)
        return $k.ExportPolicy -eq 'None' -and $w.KeySize -eq 3072 -and $w.VerifyData($d,$rsa.SignData($d,$alg,$pad),$alg,$pad) -and $rsa.VerifyData($d,$w.SignData($d,$alg,$pad),$alg,$pad)
    }finally{$w.Dispose();$k.Dispose()}
}

if([Security.Cryptography.CngKey]::Exists($Nombre)){throw "Ya existe la clave $Nombre en esta cuenta de Windows. No se ha cambiado nada."}
if($Crear -and (Test-Path -LiteralPath $Copia)){throw "La carpeta ya existe: $Copia"}
if(!$Contrasena){$Contrasena=Read-Secret $Crear}
$clave=[Net.NetworkCredential]::new('',$Contrasena).Password
if($Crear){
    if($clave.Trim().Length -lt $minimo){throw "La contraseña necesita $minimo caracteres o más."}
    $dir=(New-Item -ItemType Directory -Path $Copia).FullName
    $pem="$dir/Liv-firma.pem"
    $rsa=[Security.Cryptography.RSA]::Create(3072)
    try{
        $pbe=[Security.Cryptography.PbeParameters]::new('Aes256Cbc',$alg,1000000)
        [IO.File]::WriteAllText($pem,$rsa.ExportEncryptedPkcs8PrivateKeyPem($clave,$pbe))
        [IO.File]::WriteAllText("$dir/public.b64",[Convert]::ToBase64String($rsa.ExportParameters($false).Modulus))
        # primero se comprueba la copia; sólo entonces se guarda la clave
        $r=Read-Backup $pem $clave
        try{Save-Key $r;if(!(Test-Pair $r)){throw 'La copia y la clave guardada no coinciden.'}}finally{$r.Dispose()}
    }finally{$rsa.Dispose()}
    Copy-Item -LiteralPath $PSCommandPath "$dir/Clave.ps1"
    [IO.File]::WriteAllText("$dir/LEEME.txt",@"
COPIA DE LA CLAVE QUE FIRMA LAS ACTUALIZACIONES DE LIV
Creada el $(Get-Date -Format yyyy-MM-dd). Nombre en Windows: $Nombre

Con esta clave se firman las versiones que Liv acepta al actualizarse.
Liv-firma.pem está cifrado con tu contraseña. No guardes la contraseña
junto a este zip: con las dos cosas se pueden firmar versiones falsas.

PARA RESTAURARLA (otro PC, formateo u otra cuenta de Windows)
1. Instala PowerShell 7:   winget install Microsoft.PowerShell
2. Extrae este zip en una carpeta.
3. Abre PowerShell 7 en ella y ejecuta:
      pwsh -ExecutionPolicy Bypass -File .\Clave.ps1 -Restaurar
4. Escribe la contraseña. Debe terminar en "Clave restaurada".
5. Borra la carpeta extraída y conserva el zip.

Después, distribucion/actualizar/Empaquetar.ps1 vuelve a firmar.
Código: https://github.com/sooyaashiro/liv

Liv-firma.pem es PKCS#8 cifrado (AES-256, PBKDF2-SHA256). OpenSSL también lo abre.
public.b64 es la parte pública y no es secreta.
"@)
    Compress-Archive -Path "$dir/*" -DestinationPath "$dir/Liv-firma-copia.zip"
    "Clave creada y copia comprobada: $dir\Liv-firma-copia.zip"
}else{
    $r=Read-Backup "$Copia/Liv-firma.pem" $clave
    try{
        if([Convert]::ToBase64String($r.ExportParameters($false).Modulus) -cne [IO.File]::ReadAllText("$Copia/public.b64")){throw 'La copia no corresponde a public.b64.'}
        Save-Key $r;if(!(Test-Pair $r)){throw 'La clave restaurada no firma bien.'}
    }finally{$r.Dispose()}
    'Clave restaurada'
}
