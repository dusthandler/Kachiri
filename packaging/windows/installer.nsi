; Instalador de Windows (NSIS 3).
;
; Lo genera packaging/build.sh, que le pasa con /D el nombre, la versión y las rutas:
;   APP_NAME, APP_ID, APP_VERSION, APP_PUBLISHER, APP_DESC, EXE, DOCS, ICON, SIDE_BMP, EXTS, OUT
;
; Deja elegir para quién se instala, como cualquier instalador de Windows:
;   - Solo para mí: sin permisos de administrador, en %LOCALAPPDATA%\Programs\<nombre> y en la
;     parte del registro del usuario (HKCU).
;   - Para todos los usuarios: pide permiso de administrador (UAC) solo si se elige, y va a
;     "Archivos de programa" y a la parte del registro del equipo (HKLM).
; En los dos casos instala: acceso directo en el menú Inicio (y en el escritorio si se marca),
; "Abrir con" de los archivos de audio, la lista de aplicaciones predeterminadas de Windows y la
; entrada de Configuración > Aplicaciones con su desinstalador.
;
; No cambia el reproductor predeterminado: Windows no deja que un programa lo haga por su
; cuenta. Al terminar se puede marcar que abra la página de Configuración donde se elige.
;
; Los datos de cada usuario (playlists, estrellas, ajustes) viven en su %APPDATA%\<nombre> y
; no se tocan al actualizar.
;
; Sin ventanas:  setup.exe /S              (solo para mí)
;                setup.exe /S /ALLUSERS    (todos los usuarios; hay que lanzarlo como administrador)

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
RequestExecutionLevel user

!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"
!include "nsDialogs.nsh"
; Los tipos de archivo: define la macro ForEachExt (sale de packaging/formats.tsv).
!include "${EXTS}"

!define APP_EXE     "${APP_ID}.exe"
!define REG_APP     "Software\${APP_NAME}"
!define REG_CLASSES "Software\Classes"
!define REG_UNINST  "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}"
!define REG_APPPATH "Software\Microsoft\Windows\CurrentVersion\App Paths\${APP_EXE}"

Name "${APP_NAME}"
OutFile "${OUT}"
InstallDir ""          ; se decide en .onInit según para quién se instale (o viene con /D=)
BrandingText "${APP_NAME} ${APP_VERSION}"
ShowInstDetails nevershow
ShowUninstDetails nevershow

VIProductVersion "${APP_VERSION}.0"
VIAddVersionKey "ProductName"     "${APP_NAME}"
VIAddVersionKey "FileDescription" "${APP_NAME} Setup"
VIAddVersionKey "CompanyName"     "${APP_PUBLISHER}"
VIAddVersionKey "LegalCopyright"  "© 2026 ${APP_PUBLISHER}. MIT License."
VIAddVersionKey "FileVersion"     "${APP_VERSION}"
VIAddVersionKey "ProductVersion"  "${APP_VERSION}"

; ------------------------------------------------------------------ páginas

!define MUI_ICON   "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_NODESC
!define MUI_WELCOMEFINISHPAGE_BITMAP "${SIDE_BMP}"
!define MUI_FINISHPAGE_NOREBOOTSUPPORT
!define MUI_FINISHPAGE_TEXT "$(FinishText)"
!define MUI_FINISHPAGE_TEXT_LARGE
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION RunApp
; La segunda casilla de la página final (MUI la llama "ver el Léame") se usa para la pregunta
; del reproductor predeterminado.
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!define MUI_FINISHPAGE_SHOWREADME_TEXT "$(AskDefault)"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION OpenDefaultApps

Var Mode        ; "user" (solo para mí) o "all" (todos los usuarios)
Var ModeFixed   ; "1" si no se pregunta: se actualiza una instalación o vino por línea de órdenes
Var RadioUser
Var RadioAll

Page custom ModePageShow ModePageLeave
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Spanish"

LangString ModeTitle  ${LANG_ENGLISH} "Who is it for?"
LangString ModeTitle  ${LANG_SPANISH} "¿Para quién se instala?"
LangString ModeSub    ${LANG_ENGLISH} "Choose who will be able to use ${APP_NAME} on this computer."
LangString ModeSub    ${LANG_SPANISH} "Elige quién podrá usar ${APP_NAME} en este equipo."
LangString ModeUser   ${LANG_ENGLISH} "Just me"
LangString ModeUser   ${LANG_SPANISH} "Solo para mí"
LangString ModeUserN  ${LANG_ENGLISH} "Needs no administrator permission. Other accounts on this computer will not see it."
LangString ModeUserN  ${LANG_SPANISH} "No necesita permiso de administrador. Las demás cuentas de este equipo no lo verán."
LangString ModeAll    ${LANG_ENGLISH} "Everyone who uses this computer"
LangString ModeAll    ${LANG_SPANISH} "Para todos los usuarios de este equipo"
LangString ModeAllN   ${LANG_ENGLISH} "Windows will ask for administrator permission. Each person keeps their own playlists, ratings and settings."
LangString ModeAllN   ${LANG_SPANISH} "Windows pedirá permiso de administrador. Cada persona conserva sus propias playlists, estrellas y ajustes."
LangString NeedAdmin  ${LANG_ENGLISH} "${APP_NAME} is installed for everyone on this computer, so updating it needs administrator permission."
LangString NeedAdmin  ${LANG_SPANISH} "${APP_NAME} está instalado para todos los usuarios de este equipo: para actualizarlo hace falta permiso de administrador."
LangString FinishText ${LANG_ENGLISH} "${APP_NAME} has been installed.$\r$\n$\r$\nWindows does not let a program make itself the default: if you tick the second box, Settings will open on ${APP_NAME}'s page so you can choose it there."
LangString FinishText ${LANG_SPANISH} "${APP_NAME} ya está instalado.$\r$\n$\r$\nWindows no deja que un programa se ponga solo como predeterminado: si marcas la segunda casilla, se abrirá la Configuración en la página de ${APP_NAME} para que lo elijas allí."
LangString AskDefault ${LANG_ENGLISH} "Make it my default music player"
LangString AskDefault ${LANG_SPANISH} "Usarlo como reproductor predeterminado"
LangString SecAssoc   ${LANG_ENGLISH} "Show in “Open with” for audio files"
LangString SecAssoc   ${LANG_SPANISH} "Mostrar en «Abrir con» de los archivos de audio"
LangString SecDesktop ${LANG_ENGLISH} "Desktop shortcut"
LangString SecDesktop ${LANG_SPANISH} "Acceso directo en el escritorio"
LangString Running    ${LANG_ENGLISH} "${APP_NAME} is open.$\r$\n$\r$\nClose it and press Retry."
LangString Running    ${LANG_SPANISH} "${APP_NAME} está abierto.$\r$\n$\r$\nCiérralo y pulsa Reintentar."
LangString Need64     ${LANG_ENGLISH} "${APP_NAME} needs 64-bit Windows 10 or later."
LangString Need64     ${LANG_SPANISH} "${APP_NAME} necesita Windows 10 o posterior, de 64 bits."
LangString AskData    ${LANG_ENGLISH} "Do you also want to delete your playlists, ratings and settings?$\r$\n$\r$\nYour music files are never touched."
LangString AskData    ${LANG_SPANISH} "¿Quieres borrar también tus playlists, estrellas y ajustes?$\r$\n$\r$\nTus archivos de música no se tocan nunca."

; ------------------------------------------------------------------ utilidades

; El idioma del instalador: español también para catalán, gallego y euskera (igual que la app);
; inglés para todo lo demás.
!macro PickLanguage
  System::Call 'kernel32::GetUserDefaultUILanguage() i .r0'
  IntOp $0 $0 & 0x3FF
  ${If} $0 = 0x0A
  ${OrIf} $0 = 0x03
  ${OrIf} $0 = 0x56
  ${OrIf} $0 = 0x2D
    StrCpy $LANGUAGE ${LANG_SPANISH}
  ${Else}
    StrCpy $LANGUAGE ${LANG_ENGLISH}
  ${EndIf}
!macroend

; No se puede sustituir ni borrar el programa mientras está abierto: se avisa y se espera.
!macro EnsureClosedFunc UN
Function ${UN}EnsureClosed
  ${IfNot} ${FileExists} "$INSTDIR\${APP_EXE}"
    Return
  ${EndIf}
  again:
    ClearErrors
    FileOpen $0 "$INSTDIR\${APP_EXE}" a
    ${IfNot} ${Errors}
      FileClose $0
      Return
    ${EndIf}
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(Running)" /SD IDCANCEL IDRETRY again
    Abort
FunctionEnd
!macroend
!insertmacro EnsureClosedFunc ""
!insertmacro EnsureClosedFunc "un."

!macro NotifyShell
  ; SHCNE_ASSOCCHANGED: que el Explorador relea las asociaciones sin reiniciar la sesión.
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend

; Un tipo de archivo: su ProgID propio (nombre del tipo, icono, orden de abrir) y la mención en
; "Abrir con" de la extensión. No toca el valor por defecto de la extensión: quien la abre con
; doble clic sigue siendo quien fuera.
!macro RegExt EXT DESC
  WriteRegStr SHCTX "${REG_CLASSES}\${APP_NAME}.${EXT}" "" "${DESC}"
  WriteRegStr SHCTX "${REG_CLASSES}\${APP_NAME}.${EXT}\DefaultIcon" "" "$INSTDIR\${APP_EXE},0"
  WriteRegStr SHCTX "${REG_CLASSES}\${APP_NAME}.${EXT}\shell" "" "open"
  WriteRegStr SHCTX "${REG_CLASSES}\${APP_NAME}.${EXT}\shell\open\command" "" '"$INSTDIR\${APP_EXE}" "%1"'
  WriteRegStr SHCTX "${REG_CLASSES}\.${EXT}\OpenWithProgids" "${APP_NAME}.${EXT}" ""
  WriteRegStr SHCTX "${REG_CLASSES}\Applications\${APP_EXE}\SupportedTypes" ".${EXT}" ""
  WriteRegStr SHCTX "${REG_APP}\Capabilities\FileAssociations" ".${EXT}" "${APP_NAME}.${EXT}"
!macroend

!macro UnregExt EXT DESC
  DeleteRegKey SHCTX "${REG_CLASSES}\${APP_NAME}.${EXT}"
  DeleteRegValue SHCTX "${REG_CLASSES}\.${EXT}\OpenWithProgids" "${APP_NAME}.${EXT}"
!macroend

; Quita todo lo que RegisterAll apunta (y nada más: las claves de las extensiones son de todos
; los programas y se quedan).
!macro UnregisterAll
  !insertmacro ForEachExt UnregExt
  DeleteRegKey SHCTX "${REG_CLASSES}\Applications\${APP_EXE}"
  DeleteRegKey SHCTX "${REG_APP}\Capabilities"
  DeleteRegValue SHCTX "Software\RegisteredApplications" "${APP_NAME}"
!macroend

; ------------------------------------------------------------------ instalar

; Para quién se instala. SHCTX es HKCU o HKLM según el modo, y $SMPROGRAMS / $DESKTOP son los
; del usuario o los comunes.
!macro SetMode M
  StrCpy $Mode "${M}"
  ${If} $Mode == "all"
    SetShellVarContext all
  ${Else}
    SetShellVarContext current
  ${EndIf}
!macroend

; ¿Este proceso tiene ya permisos de administrador? Deja "1" o "0" en $R9.
!macro IsAdminFunc UN
Function ${UN}IsAdmin
  UserInfo::GetAccountType
  Pop $R9
  ${If} $R9 == "Admin"
    StrCpy $R9 1
  ${Else}
    StrCpy $R9 0
  ${EndIf}
  !ifdef TEST_NOADMIN
    ; Solo en el instalador de pruebas: finge que no hay permisos mientras no se haya "elevado".
    ${GetParameters} $R8
    ClearErrors
    ${GetOptions} $R8 "/ELEVATED" $R7
    ${If} ${Errors}
      StrCpy $R9 0
    ${EndIf}
    ClearErrors
  !endif
FunctionEnd
!macroend
!insertmacro IsAdminFunc ""
!insertmacro IsAdminFunc "un."

; La carpeta de destino si no vino con /D=: la de la instalación que haya, o la habitual del modo.
Function DefaultDir
  ReadRegStr $INSTDIR SHCTX "${REG_APP}" "InstallDir"
  ${If} $INSTDIR == ""
    ${If} $Mode == "all"
      StrCpy $INSTDIR "$PROGRAMFILES64\${APP_NAME}"
    ${Else}
      StrCpy $INSTDIR "$LOCALAPPDATA\Programs\${APP_NAME}"
    ${EndIf}
  ${EndIf}
FunctionEnd

Function .onInit
  !insertmacro PickLanguage
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "$(Need64)" /SD IDOK
    Abort
  ${EndIf}
  SetRegView 64

  ; 1) Lo que se pida por línea de órdenes manda.
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/ALLUSERS" $R1
  ${IfNot} ${Errors}
    StrCpy $Mode "all"
    StrCpy $ModeFixed 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/CURRENTUSER" $R1
  ${IfNot} ${Errors}
    StrCpy $Mode "user"
    StrCpy $ModeFixed 1
  ${EndIf}
  ClearErrors
  ; 2) Si ya está instalado, se actualiza tal como esté: no se pregunta otra vez.
  ${If} $Mode == ""
    ReadRegStr $R1 HKCU "${REG_APP}" "InstallDir"
    ReadRegStr $R2 HKLM "${REG_APP}" "InstallDir"
    ${If} $R1 != ""
      StrCpy $Mode "user"
      StrCpy $ModeFixed 1
    ${ElseIf} $R2 != ""
      StrCpy $Mode "all"
      StrCpy $ModeFixed 1
    ${Else}
      StrCpy $Mode "user"   ; 3) instalación nueva: se pregunta, con "solo para mí" marcado
    ${EndIf}
  ${EndIf}

  ; "Todos los usuarios" sin ser administrador: pedir el permiso ya (se está actualizando).
  ${If} $Mode == "all"
    Call IsAdmin
    ${If} $R9 == 0
      ${If} ${Silent}
        SetErrorLevel 740   ; ERROR_ELEVATION_REQUIRED
        Abort
      ${EndIf}
      MessageBox MB_OKCANCEL|MB_ICONINFORMATION "$(NeedAdmin)" IDOK +2
        Abort
      Call Elevate
      Abort
    ${EndIf}
  ${EndIf}

  ${If} $Mode == "all"
    !insertmacro SetMode all
  ${Else}
    !insertmacro SetMode user
  ${EndIf}
  ${If} $INSTDIR == ""
    Call DefaultDir
  ${EndIf}
FunctionEnd

; Vuelve a abrir este instalador con permiso de administrador (aquí sale el aviso de Windows),
; ya en modo "todos los usuarios". Si el permiso se concede, este proceso termina; si se
; cancela, vuelve con el indicador de error puesto.
Function Elevate
  ClearErrors
  ExecShell "runas" "$EXEPATH" "/ALLUSERS /ELEVATED"
  ${IfNot} ${Errors}
    Quit
  ${EndIf}
FunctionEnd

Function ModePageShow
  ${If} $ModeFixed == 1
    Abort
  ${EndIf}
  !insertmacro MUI_HEADER_TEXT "$(ModeTitle)" "$(ModeSub)"
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateRadioButton} 0 6u 100% 12u "$(ModeUser)"
  Pop $RadioUser
  ${NSD_CreateLabel} 11u 20u 96% 18u "$(ModeUserN)"
  Pop $0
  ${NSD_CreateRadioButton} 0 48u 100% 12u "$(ModeAll)"
  Pop $RadioAll
  ${NSD_CreateLabel} 11u 62u 96% 26u "$(ModeAllN)"
  Pop $0
  ${If} $Mode == "all"
    ${NSD_Check} $RadioAll
  ${Else}
    ${NSD_Check} $RadioUser
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function ModePageLeave
  ${NSD_GetState} $RadioAll $0
  ${If} $0 == ${BST_CHECKED}
    Call IsAdmin
    ${If} $R9 == 0
      Call Elevate
      Abort      ; se canceló el permiso: seguimos en esta página
    ${EndIf}
    !insertmacro SetMode all
  ${Else}
    !insertmacro SetMode user
  ${EndIf}
  Call DefaultDir
FunctionEnd

; Abrir Kachiri al terminar. Si el instalador se elevó, se lanza a través del Explorador para
; que arranque con los permisos normales del usuario y no como administrador.
Function RunApp
  ${If} $Mode == "all"
    Exec '"$WINDIR\explorer.exe" "$INSTDIR\${APP_EXE}"'
  ${Else}
    Exec '"$INSTDIR\${APP_EXE}"'
  ${EndIf}
FunctionEnd

; La página de Configuración > Aplicaciones > Aplicaciones predeterminadas de este programa
; (Windows 11; en Windows 10 abre la lista general).
Function OpenDefaultApps
  ${If} $Mode == "all"
    Exec '"$WINDIR\explorer.exe" "ms-settings:defaultapps?registeredAppMachine=${APP_NAME}"'
  ${Else}
    ExecShell "open" "ms-settings:defaultapps?registeredAppUser=${APP_NAME}"
  ${EndIf}
FunctionEnd

Section "${APP_NAME}" SecApp
  SectionIn RO
  Call EnsureClosed
  SetOutPath "$INSTDIR"
  File "/oname=${APP_EXE}" "${EXE}"
  File "${DOCS}\LICENSE.txt"
  File "${DOCS}\THIRD-PARTY-LICENSES.txt"
  File "${DOCS}\README.txt"
  File "${DOCS}\LEEME.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; La carpeta de datos del usuario (el programa también la crea si falta).
  ${If} $Mode == "user"
    CreateDirectory "$APPDATA\${APP_NAME}"
  ${EndIf}

  CreateShortcut "$SMPROGRAMS\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"

  WriteRegStr SHCTX "${REG_APP}" "InstallDir" "$INSTDIR"
  ; Para poder abrirlo escribiendo su nombre en Ejecutar (Win+R).
  WriteRegStr SHCTX "${REG_APPPATH}" "" "$INSTDIR\${APP_EXE}"
  WriteRegStr SHCTX "${REG_APPPATH}" "Path" "$INSTDIR"

  ; Configuración > Aplicaciones.
  WriteRegStr SHCTX "${REG_UNINST}" "InstallMode" "$Mode"
  WriteRegStr SHCTX "${REG_UNINST}" "DisplayName" "${APP_NAME}"
  WriteRegStr SHCTX "${REG_UNINST}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr SHCTX "${REG_UNINST}" "Publisher" "${APP_PUBLISHER}"
  WriteRegStr SHCTX "${REG_UNINST}" "DisplayIcon" "$INSTDIR\${APP_EXE}"
  WriteRegStr SHCTX "${REG_UNINST}" "InstallLocation" "$INSTDIR"
  WriteRegStr SHCTX "${REG_UNINST}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr SHCTX "${REG_UNINST}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD SHCTX "${REG_UNINST}" "NoModify" 1
  WriteRegDWORD SHCTX "${REG_UNINST}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD SHCTX "${REG_UNINST}" "EstimatedSize" "$0"

  ; Si una instalación anterior se apuntó en "Abrir con" y ahora se desmarca, que no quede.
  !insertmacro UnregisterAll
SectionEnd

Section "$(SecAssoc)" SecOpenWith
  WriteRegStr SHCTX "${REG_CLASSES}\Applications\${APP_EXE}" "FriendlyAppName" "${APP_NAME}"
  WriteRegStr SHCTX "${REG_CLASSES}\Applications\${APP_EXE}\shell\open\command" "" '"$INSTDIR\${APP_EXE}" "%1"'
  !insertmacro ForEachExt RegExt
  ; Configuración > Aplicaciones > Aplicaciones predeterminadas.
  WriteRegStr SHCTX "${REG_APP}\Capabilities" "ApplicationName" "${APP_NAME}"
  WriteRegStr SHCTX "${REG_APP}\Capabilities" "ApplicationDescription" "${APP_DESC}"
  WriteRegStr SHCTX "Software\RegisteredApplications" "${APP_NAME}" "${REG_APP}\Capabilities"
SectionEnd

Section /o "$(SecDesktop)" SecDesk
  CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
SectionEnd

Section "-notify"
  !insertmacro NotifyShell
SectionEnd

; ------------------------------------------------------------------ desinstalar

Function un.onInit
  !insertmacro PickLanguage
  SetRegView 64
  ; ¿Esta copia es la de todos los usuarios? Entonces hace falta permiso de administrador.
  ReadRegStr $R0 HKLM "${REG_APP}" "InstallDir"
  ${If} $R0 == $INSTDIR
    Call un.IsAdmin
    ${If} $R9 == 0
      ${If} ${Silent}
        SetErrorLevel 740
        Abort
      ${EndIf}
      ClearErrors
      ExecShell "runas" "$INSTDIR\uninstall.exe" "/ELEVATED"
      Abort
    ${EndIf}
    !insertmacro SetMode all
  ${Else}
    !insertmacro SetMode user
  ${EndIf}
FunctionEnd

Section "Uninstall"
  Call un.EnsureClosed
  ; Solo lo que se instaló: si alguien eligió una carpeta con más cosas, no se las lleva.
  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\THIRD-PARTY-LICENSES.txt"
  Delete "$INSTDIR\README.txt"
  Delete "$INSTDIR\LEEME.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APP_NAME}.lnk"
  Delete "$DESKTOP\${APP_NAME}.lnk"

  !insertmacro UnregisterAll
  DeleteRegKey SHCTX "${REG_APPPATH}"
  DeleteRegKey SHCTX "${REG_UNINST}"
  DeleteRegKey SHCTX "${REG_APP}"
  !insertmacro NotifyShell

  ; Los datos son de cada usuario. Instalado solo para uno, se le pregunta (en modo silencioso
  ; se conservan); instalado para todos, se dejan: cada cual tiene los suyos.
  ${If} $Mode == "user"
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "$(AskData)" /SD IDNO IDNO keep
      RMDir /r "$APPDATA\${APP_NAME}"
    keep:
  ${EndIf}
SectionEnd
