// SPDX-License-Identifier: GPL-3.0-or-later
// PSP-Connect: the postoffice client's sockets, carried over USB by usblink.prx
// instead of Wi-Fi. Same contract as sock_impl_psp.c. The PC app makes the real
// TCP connection; address 0.0.0.0 means "the server the PC app uses".

#include <pspthreadman.h>
#include <string.h>

#include "postoffice_client.h"
#include "sock_impl.h"
#include "log_impl.h"
#include "usblink.h"

// Blocking loops re-check their abort flag at least this often.
#define WAIT_US 10000
#define CONNECT_TIMEOUT_US 5000000

void to_native_sock_addr(native_sock_addr *dst, const struct aemu_post_office_sock_addr *src){
	dst->sin_family = AF_INET;
	dst->sin_addr.s_addr = src->addr;
	dst->sin_port = src->port;
}

void to_native_sock6_addr(native_sock6_addr *dst, const struct aemu_post_office_sock6_addr *src){
	// cannot do this on psp
}

static unsigned int port_from_net(unsigned short p){
	return ((p & 0xFF) << 8) | (p >> 8);
}

int native_connect_tcp_sock(void *addr, int addrlen){
	native_sock_addr *native_addr = addr;
	int handle = usblinkSockOpen(native_addr->sin_addr.s_addr, port_from_net(native_addr->sin_port), CONNECT_TIMEOUT_US);
	if (handle < 0){
		LOG("%s: usb connect to port %u failed, %d\n", __func__, port_from_net(native_addr->sin_port), handle);
		return AEMU_POSTOFFICE_CLIENT_SESSION_NETWORK;
	}
	return handle;
}

int native_send_till_done(int fd, const char *buf, int len, bool non_block, bool *abort){
	int write_offset = 0;
	while(write_offset != len){
		if (*abort){
			return NATIVE_SOCK_ABORTED;
		}
		int write_status = usblinkSockSend(fd, &buf[write_offset], len - write_offset);
		if (write_status == USBLINK_ERR_AGAIN){
			if (non_block && write_offset == 0){
				return AEMU_POSTOFFICE_CLIENT_SESSION_WOULD_BLOCK;
			}
			// Keep going: blocking mode, or part of the message is already queued
			usblinkSockWait(fd, USBLINK_ST_WRITABLE | USBLINK_ST_ERROR | USBLINK_ST_PEER_CLOSED, WAIT_US);
			continue;
		}
		if (write_status < 0){
			LOG("%s: failed sending, %d\n", __func__, write_status);
			return -1;
		}
		write_offset += write_status;
	}
	return write_offset;
}

int native_recv(int fd, char *buf, int len){
	int recv_status = usblinkSockRecv(fd, buf, len, 0);
	if (recv_status >= 0){
		return recv_status;
	}
	if (recv_status == USBLINK_ERR_AGAIN){
		return AEMU_POSTOFFICE_CLIENT_SESSION_WOULD_BLOCK;
	}
	LOG("%s: failed receiving, %d\n", __func__, recv_status);
	return -1;
}

int native_recv_till_done(int fd, char *buf, int len, bool non_block, bool *abort){
	int read_offset = 0;
	while(read_offset != len){
		if (*abort){
			return NATIVE_SOCK_ABORTED;
		}
		int recv_status = native_recv(fd, &buf[read_offset], len - read_offset);
		if (recv_status == 0){
			return recv_status;
		}
		if (recv_status < 0){
			if (recv_status == AEMU_POSTOFFICE_CLIENT_SESSION_WOULD_BLOCK){
				if (non_block && read_offset == 0){
					return AEMU_POSTOFFICE_CLIENT_SESSION_WOULD_BLOCK;
				}
				// Keep going: blocking mode, or part of the message has arrived
				usblinkSockWait(fd, USBLINK_ST_READABLE, WAIT_US);
				continue;
			}
			return recv_status;
		}
		read_offset += recv_status;
	}
	return read_offset;
}

int native_close_tcp_sock(int sock){
	return usblinkSockClose(sock);
}

int native_peek(int fd, char *buf, int len){
	int read_result = usblinkSockRecv(fd, buf, len, USBLINK_RECV_PEEK);
	if (read_result >= 0){
		return read_result;
	}
	if (read_result == USBLINK_ERR_AGAIN){
		return AEMU_POSTOFFICE_CLIENT_SESSION_WOULD_BLOCK;
	}
	LOG("%s: failed peeking, %d\n", __func__, read_result);
	return -1;
}

bool native_send_buf_not_full(int fd){
	int state = usblinkSockState(fd);
	return state >= 0 && (state & USBLINK_ST_WRITABLE);
}

bool native_hung_up(int fd){
	uint8_t buf;
	int peek_result = native_peek(fd, (char *)&buf, sizeof(buf));
	if (peek_result == AEMU_POSTOFFICE_CLIENT_SESSION_WOULD_BLOCK ||
		peek_result == sizeof(buf)
	){
		return false;
	}
	return true;
}
