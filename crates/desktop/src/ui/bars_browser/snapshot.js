(() => {
    if (document.querySelector('input[type="password"],input[name="Password"],input[name="AF2_Code"]')) {
        return {state: 'authentication'};
    }
    if (!document.documentElement || document.readyState === 'loading') {
        return {state: 'loading'};
    }
    // Serialize an inert clone. The HTML selected attribute can describe the
    // initial server value, not the current selection after BARS AJAX updates.
    const copy = document.documentElement.cloneNode(true);
    const selector = 'select#ddl_StudyFilterSemester';
    const original = document.querySelectorAll(selector);
    copy.querySelectorAll(selector).forEach((select, i) => {
        Array.from(select.options).forEach((option, j) => {
            option.toggleAttribute('selected', original[i].options[j].selected);
        });
    });
    copy.querySelectorAll('script,style,noscript,template').forEach(node => node.remove());
    copy.querySelectorAll('input[value],textarea').forEach(node => {
        node.removeAttribute('value');
        if (node.localName === 'textarea') node.textContent = '';
    });
    const html = copy.outerHTML;
    return html.length <= 1000000 ? {state: 'ready', html} : {state: 'oversize'};
})()
