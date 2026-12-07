/*
 * PSP-Connect: the lobby ("meta") connection to the adhocctl server.
 *
 * Built with PSPCONNECT, the connection goes over USB through usblink.prx and
 * the PC app; otherwise it is aemu's original Wi-Fi socket. Every send, receive
 * and close of _metasocket goes through here.
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

#include "common.h"

#ifdef PSPCONNECT
#include "usblink.h"
#endif

/**
 * Send to the lobby server; best effort, like aemu's original non-blocking send.
 * @return bytes sent or < 0
 */
int _metaSend(const void *buf, int len)
{
#ifdef PSPCONNECT
	if (_metasocket < 0)
		return -1;
	// Lobby messages are small and the channel buffer holds 8 KB, so waiting is rare.
	const char *p = (const char *)buf;
	int done = 0;
	int waits = 0;
	while (done < len)
	{
		int sent = usblinkSockSend(_metasocket, p + done, len - done);
		if (sent == USBLINK_ERR_AGAIN)
		{
			if (++waits > 100)
				return -1;
			usblinkSockWait(_metasocket, USBLINK_ST_WRITABLE | USBLINK_ST_ERROR | USBLINK_ST_PEER_CLOSED, 10000);
			continue;
		}
		if (sent < 0)
			return sent;
		done += sent;
	}
	return done;
#else
	return sceNetInetSend(_metasocket, buf, len, INET_MSG_DONTWAIT);
#endif
}

/**
 * Non-blocking receive from the lobby server.
 * @return bytes received, 0 when nothing has arrived, < 0 when the connection is gone
 *         (USB only: aemu's Wi-Fi code never noticed a lost connection)
 */
int _metaRecv(void *buf, int len)
{
#ifdef PSPCONNECT
	if (_metasocket < 0)
		return -1;
	int received = usblinkSockRecv(_metasocket, buf, len, 0);
	if (received == USBLINK_ERR_AGAIN)
		return 0;
	if (received == 0)
		return -1; // the server closed the connection
	return received;
#else
	int received = sceNetInetRecv(_metasocket, buf, len, INET_MSG_DONTWAIT);
	return received > 0 ? received : 0;
#endif
}

void _metaClose(void)
{
	if (_metasocket >= 0)
	{
#ifdef PSPCONNECT
		usblinkSockClose(_metasocket);
#else
		sceNetInetClose(_metasocket);
#endif
	}
	_metasocket = -1;
}

#ifdef PSPCONNECT
/**
 * Connect to the lobby through the PC app (address 0.0.0.0 = the PC app's server).
 * @return handle or < 0
 */
int _metaOpen(unsigned int timeout_us)
{
	return usblinkSockOpen(0, ADHOCCTL_METAPORT, timeout_us);
}
#endif
