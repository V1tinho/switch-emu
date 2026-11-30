/* Substituto mínimo do services/applet.h da libnx: só o que vi.c e nv.c usam.
 * Os homebrews de teste rodam sem applet (AppletType_None), como o hbloader indica. */
#pragma once
#include "../types.h"
#include "../result.h"

typedef enum {
    AppletType_None = -2,
    AppletType_Default = -1,
    AppletType_Application = 0,
    AppletType_SystemApplet = 1,
    AppletType_LibraryApplet = 2,
    AppletType_OverlayApplet = 3,
    AppletType_SystemApplication = 4,
} AppletType;

AppletType appletGetAppletType(void);
u64 appletGetAppletResourceUserId(void);
Result appletCreateManagedDisplayLayer(u64 *out);
