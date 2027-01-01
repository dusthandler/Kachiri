# Cierra el paquete de la Microsoft Store con las herramientas del Windows SDK.
#   pack.ps1 -Carpeta dist\store\Kachiri -Salida dist\store\Kachiri-1.2.0-store.msix
# No va firmado: lo firma la propia Store.
param([Parameter(Mandatory)][string]$Carpeta, [Parameter(Mandatory)][string]$Salida)
$ErrorActionPreference = "Stop"
$bin = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\makeappx.exe" |
    Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1 | ForEach-Object { $_.DirectoryName }
if (-not $bin) { throw "Hace falta el Windows SDK (makeappx.exe y makepri.exe)" }
$Carpeta = (Resolve-Path -LiteralPath $Carpeta).Path
$trabajo = Join-Path ([IO.Path]::GetTempPath()) ("kachiri-store-" + [guid]::NewGuid().ToString("N"))
Copy-Item -LiteralPath $Carpeta $trabajo -Recurse
try {
    # El indice de los recursos: que icono toca en cada pantalla y los textos de cada idioma
    $config = "$trabajo.xml"
    & "$bin\makepri.exe" createconfig /cf $config /dq en-US /pv 10.0.0 /o
    if ($LASTEXITCODE) { throw "makepri createconfig: $LASTEXITCODE" }
    # En un solo archivo: sin esto, las pantallas con mas resolucion irian en paquetes aparte
    $xml = [xml](Get-Content -LiteralPath $config -Raw)
    $sueltos = $xml.SelectSingleNode("//packaging"); if ($sueltos) { [void]$sueltos.ParentNode.RemoveChild($sueltos); $xml.Save($config) }
    & "$bin\makepri.exe" new /pr $trabajo /cf $config /mn "$trabajo\AppxManifest.xml" /of "$trabajo\resources.pri" /o
    if ($LASTEXITCODE) { throw "makepri new: $LASTEXITCODE" }
    Remove-Item -LiteralPath "$trabajo\Strings" -Recurse -Force   # ya estan dentro de resources.pri
    & "$bin\makeappx.exe" pack /d $trabajo /p $Salida /o
    if ($LASTEXITCODE) { throw "makeappx: $LASTEXITCODE" }
} finally {
    Remove-Item -LiteralPath $trabajo, "$trabajo.xml" -Recurse -Force -ErrorAction SilentlyContinue
}
