//! Access cookies only through WebView2's own isolated profile. No document
//! script, DevTools protocol, profile scraping, or native HTTP is involved.
use super::{take_pwstr, wide};
use crate::bars_browser_state::{BrowserCookie, BrowserCookies, MAX_COOKIES, SameSite};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::{Error, Interface, PCWSTR, PWSTR, Result};
use zeroize::Zeroizing;

pub(super) fn manager(view: &ICoreWebView2) -> Result<ICoreWebView2CookieManager> {
    unsafe { view.cast::<ICoreWebView2_2>()?.CookieManager() }
}

pub(super) fn read(list: ICoreWebView2CookieList) -> Result<BrowserCookies> {
    unsafe {
        let mut count = 0;
        list.Count(&mut count)?;
        if count as usize > MAX_COOKIES {
            return Err(Error::empty());
        }
        let mut cookies = Vec::new();
        for index in 0..count {
            let item = list.GetValueAtIndex(index)?;
            let mut field = PWSTR::null();
            item.Domain(&mut field)?;
            let domain = take_pwstr(field);
            if !matches!(domain.as_str(), "bars.mpei.ru" | ".bars.mpei.ru") {
                continue;
            }
            item.Name(&mut field)?;
            let name = take_pwstr(field);
            item.Path(&mut field)?;
            let path = take_pwstr(field);
            let mut session = false.into();
            let mut http_only = false.into();
            let mut same_site = COREWEBVIEW2_COOKIE_SAME_SITE_KIND_LAX;
            let mut expires = 0.0;
            item.IsSession(&mut session)?;
            item.IsHttpOnly(&mut http_only)?;
            item.SameSite(&mut same_site)?;
            if !session.as_bool() {
                item.Expires(&mut expires)?;
            }
            item.Value(&mut field)?;
            let value = take_pwstr(field);
            let cookie = BrowserCookie {
                name,
                domain,
                path,
                value,
                expires: (!session.as_bool()).then_some(expires),
                http_only: http_only.as_bool(),
                // A restored cookie is never usable in a cross-site context.
                same_site: if same_site == COREWEBVIEW2_COOKIE_SAME_SITE_KIND_STRICT {
                    SameSite::Strict
                } else {
                    SameSite::Lax
                },
            };
            if !cookie.valid() {
                return Err(Error::empty());
            }
            if cookie.live() {
                cookies.push(cookie);
            }
        }
        Ok(BrowserCookies(cookies))
    }
}

pub(super) fn restore(view: &ICoreWebView2, cookies: &BrowserCookies) -> Result<bool> {
    if !cookies.valid() {
        return Err(Error::empty());
    }
    let manager = manager(view)?;
    let result = (|| {
        let mut restored = false;
        for cookie in cookies.0.iter().filter(|cookie| cookie.live()) {
            let value = Zeroizing::new(wide(&cookie.value));
            unsafe {
                let item = manager.CreateCookie(
                    PCWSTR(wide(&cookie.name).as_ptr()),
                    PCWSTR(value.as_ptr()),
                    PCWSTR(wide(&cookie.domain).as_ptr()),
                    PCWSTR(wide(&cookie.path).as_ptr()),
                )?;
                item.SetIsSecure(true)?;
                item.SetIsHttpOnly(cookie.http_only)?;
                item.SetSameSite(match cookie.same_site {
                    SameSite::Lax => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_LAX,
                    SameSite::Strict => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_STRICT,
                })?;
                if let Some(expires) = cookie.expires {
                    item.SetExpires(expires)?;
                }
                manager.AddOrUpdateCookie(&item)?;
                restored = true;
            }
        }
        Ok(restored)
    })();
    if result.is_err() {
        // Never navigate with a partially restored session.
        unsafe { manager.DeleteAllCookies()? };
    }
    result
}
