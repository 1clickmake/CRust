/**
 * CEditor v1.1.0 (Pure Vanilla JS)
 * Minimal Single-Row Responsive Toolbar + Floating Popovers + Glassmorphism UI
 * https://github.com/1clickmake/CEditor
 */

class CEditor {
    constructor(selector, options = {}) {
        this.container = typeof selector === 'string' ? document.querySelector(selector) : selector;
        if (!this.container) {
            console.error(`CEditor Error: Selector '${selector}' not found.`);
            return;
        }

        this.options = {
            placeholder: options.placeholder || '여기에 내용을 입력하세요...',
            height: options.height || '300px',
            imageUploadUrl: options.imageUploadUrl || (typeof ceditorUploadUrl !== 'undefined' ? ceditorUploadUrl : (typeof asamiyaEditorUploadUrl !== 'undefined' ? asamiyaEditorUploadUrl : '')),
            fileUploadUrl: options.fileUploadUrl || (typeof ceditorFileUploadUrl !== 'undefined' ? ceditorFileUploadUrl : (typeof asamiyaEditorFileUploadUrl !== 'undefined' ? asamiyaEditorFileUploadUrl : '')),
            csrfToken: options.csrfToken || (typeof ceditorCsrfToken !== 'undefined' ? ceditorCsrfToken : (typeof asamiyaCsrfToken !== 'undefined' ? asamiyaCsrfToken : '')),
            fallbackBase64: options.fallbackBase64 !== false,
        };

        this.isHTMLMode = false;
        this.initialContent = this.container.innerHTML;
        this.container.innerHTML = '';

        this.initUI();
        this.bindEvents();
    }

    initUI() {
        this.wrapper = document.createElement('div');
        this.wrapper.className = 'ceditor-wrapper';

        this.toolbar = document.createElement('div');
        this.toolbar.className = 'ceditor-toolbar';
        this.toolbar.innerHTML = this.getToolbarHTML();

        this.contentArea = document.createElement('div');
        this.contentArea.className = 'ceditor-content';
        this.contentArea.contentEditable = true;
        this.contentArea.style.height = this.options.height;
        this.contentArea.setAttribute('data-placeholder', this.options.placeholder);
        this.contentArea.innerHTML = this.initialContent;

        this.htmlArea = document.createElement('textarea');
        this.htmlArea.className = 'ceditor-html-area';
        this.htmlArea.style.height = this.options.height;
        this.htmlArea.spellcheck = false;

        this.wrapper.appendChild(this.toolbar);
        this.wrapper.appendChild(this.contentArea);
        this.wrapper.appendChild(this.htmlArea);
        this.container.appendChild(this.wrapper);

        document.execCommand('defaultParagraphSeparator', false, 'p');
        document.execCommand('styleWithCSS', false, true);
    }

    getToolbarHTML() {
        return `
            <div class="ceditor-toolbar-main">
                <div class="ceditor-toolbar-group">
                    <select class="ceditor-select" data-role="blockformat" title="Text Style">
                        <option value="P">Paragraph</option>
                        <option value="H1">Heading 1</option>
                        <option value="H2">Heading 2</option>
                        <option value="BLOCKQUOTE">Quote</option>
                    </select>
                </div>

                <div class="ceditor-toolbar-group">
                    <button type="button" class="ceditor-btn" data-command="bold" title="Bold"><i class="fas fa-bold"></i></button>
                    <button type="button" class="ceditor-btn" data-command="italic" title="Italic"><i class="fas fa-italic"></i></button>
                    <button type="button" class="ceditor-btn ceditor-btn-text" data-popover-toggle="style" title="Text Style &amp; Color"><b>A</b><i class="fas fa-caret-down" style="font-size:10px;margin-left:3px;"></i></button>
                </div>

                <div class="ceditor-toolbar-group">
                    <button type="button" class="ceditor-btn" data-command="insertImage" title="Insert Image"><i class="fas fa-image"></i></button>
                    ${this.options.fileUploadUrl ? '<button type="button" class="ceditor-btn" data-command="insertFile" title="Attach File"><i class="fas fa-paperclip"></i></button>' : ''}
                    <button type="button" class="ceditor-btn" data-command="createLink" title="Insert Link"><i class="fas fa-link"></i></button>
                </div>

                <div class="ceditor-toolbar-spacer"></div>

                <div class="ceditor-toolbar-group ceditor-group-more">
                    <button type="button" class="ceditor-btn ceditor-more-btn" data-popover-toggle="more" title="More Tools"><i class="fas fa-ellipsis-h"></i></button>
                </div>
            </div>

            <div class="ceditor-popover ceditor-popover-style" data-popover="style">
                <div class="ceditor-pop-row">
                    <select class="ceditor-select ceditor-pop-select" data-role="fontsize" title="Font Size">
                        <option value="">Size</option>
                        <option value="12px">12px</option>
                        <option value="14px">14px</option>
                        <option value="16px">16px</option>
                        <option value="18px">18px</option>
                        <option value="20px">20px</option>
                        <option value="24px">24px</option>
                        <option value="30px">30px</option>
                        <option value="36px">36px</option>
                    </select>
                    <label class="ceditor-color-wrap" title="Text Color">
                        <span>A</span>
                        <input type="color" class="ceditor-color-picker" data-role="forecolor" value="#4facfe">
                    </label>
                    <label class="ceditor-color-wrap" title="Highlight Color">
                        <span style="background:#fde047;color:#0f172a;padding:0 3px;border-radius:3px;">H</span>
                        <input type="color" class="ceditor-color-picker" data-role="backcolor" value="#ffff00">
                    </label>
                </div>
                <div class="ceditor-pop-row">
                    <button type="button" class="ceditor-btn" data-command="underline" title="Underline"><i class="fas fa-underline"></i></button>
                    <button type="button" class="ceditor-btn" data-command="strikeThrough" title="Strikethrough"><i class="fas fa-strikethrough"></i></button>
                    <button type="button" class="ceditor-btn" data-command="removeFormat" title="Clear Format"><i class="fas fa-eraser"></i></button>
                </div>
            </div>

            <div class="ceditor-popover ceditor-popover-more" data-popover="more">
                <div class="ceditor-pop-grid">
                    <button type="button" class="ceditor-pop-item" data-command="justifyLeft" title="Align Left"><i class="fas fa-align-left"></i><span>Left</span></button>
                    <button type="button" class="ceditor-pop-item" data-command="justifyCenter" title="Align Center"><i class="fas fa-align-center"></i><span>Center</span></button>
                    <button type="button" class="ceditor-pop-item" data-command="justifyRight" title="Align Right"><i class="fas fa-align-right"></i><span>Right</span></button>
                    <button type="button" class="ceditor-pop-item" data-command="insertUnorderedList" title="Bullet List"><i class="fas fa-list-ul"></i><span>Bullets</span></button>
                    <button type="button" class="ceditor-pop-item" data-command="insertOrderedList" title="Numbered List"><i class="fas fa-list-ol"></i><span>Numbers</span></button>
                    <button type="button" class="ceditor-pop-item" data-command="insertTable" title="Insert Table"><i class="fas fa-table"></i><span>Table</span></button>
                    <button type="button" class="ceditor-pop-item" data-command="insertYoutube" title="Embed YouTube"><i class="fab fa-youtube"></i><span>YouTube</span></button>
                    <button type="button" class="ceditor-pop-item" data-command="insertHorizontalRule" title="Divider"><i class="fas fa-minus"></i><span>Divider</span></button>
                    <button type="button" class="ceditor-pop-item" data-command="undo" title="Undo"><i class="fas fa-undo"></i><span>Undo</span></button>
                    <button type="button" class="ceditor-pop-item" data-command="redo" title="Redo"><i class="fas fa-redo"></i><span>Redo</span></button>
                    <button type="button" class="ceditor-pop-item" data-command="toggleHTML" title="HTML Source"><i class="fas fa-code"></i><span>HTML</span></button>
                </div>
            </div>
        `;
    }

    closePopovers() {
        this.toolbar.querySelectorAll('.ceditor-popover.open').forEach(p => p.classList.remove('open'));
        this.toolbar.querySelectorAll('[data-popover-toggle].active').forEach(b => b.classList.remove('active'));
    }

    bindEvents() {
        const buttons = this.toolbar.querySelectorAll('[data-command]');

        this.toolbar.querySelectorAll('[data-popover-toggle]').forEach(toggle => {
            toggle.addEventListener('click', (e) => {
                e.preventDefault();
                e.stopPropagation();
                const name = toggle.getAttribute('data-popover-toggle');
                const pop = this.toolbar.querySelector(`[data-popover="${name}"]`);
                const wasOpen = pop && pop.classList.contains('open');
                this.closePopovers();
                if (pop && !wasOpen) {
                    pop.classList.add('open');
                    toggle.classList.add('active');
                }
            });
        });

        document.addEventListener('click', (e) => {
            if (!this.wrapper.contains(e.target)) {
                this.closePopovers();
            }
        });

        buttons.forEach(btn => {
            btn.addEventListener('click', (e) => {
                e.preventDefault();
                const command = btn.getAttribute('data-command');
                const value = btn.getAttribute('data-value') || null;

                if (command === 'createLink') {
                    this.closePopovers();
                    const url = prompt('링크 URL을 입력하세요 (URL):', 'https://');
                    if (!url) return;
                    const trimmed = url.trim();
                    if (!/^(https?:\/\/|\/)/i.test(trimmed)) {
                        alert('http://, https:// 또는 / 로 시작하는 안전한 URL만 입력할 수 있습니다.');
                        return;
                    }
                    this.contentArea.focus();
                    const selection = window.getSelection();
                    const selectedText = selection.toString() || trimmed;
                    const linkHTML = `<a href="${this.escapeHtml(trimmed)}" target="_blank" rel="noopener noreferrer">${this.escapeHtml(selectedText)}</a>`;
                    document.execCommand('insertHTML', false, linkHTML);
                    this.updateToolbarState(buttons);
                    return;
                }

                if (command === 'insertImage') {
                    this.closePopovers();
                    this.handleImageUpload();
                    return;
                }

                if (command === 'insertFile') {
                    this.closePopovers();
                    this.handleFileUpload();
                    return;
                }

                if (command === 'insertYoutube') {
                    this.closePopovers();
                    this.handleYoutubeEmbed();
                    return;
                }

                if (command === 'insertTable') {
                    this.closePopovers();
                    this.handleTableInsert();
                    return;
                }

                if (command === 'toggleHTML') {
                    this.closePopovers();
                    this.toggleHTMLMode(btn);
                    return;
                }

                if (this.isHTMLMode) return;

                document.execCommand(command, false, value);
                this.contentArea.focus();
                this.updateToolbarState(buttons);
                if (btn.classList.contains('ceditor-pop-item')) {
                    this.closePopovers();
                }
            });
        });

        const blockSelect = this.toolbar.querySelector('[data-role="blockformat"]');
        if (blockSelect) {
            blockSelect.addEventListener('change', (e) => {
                if (this.isHTMLMode) return;
                const tag = e.target.value;
                this.contentArea.focus();
                document.execCommand('formatBlock', false, tag);
            });
        }

        const fontSizeSelect = this.toolbar.querySelector('[data-role="fontsize"]');
        if (fontSizeSelect) {
            fontSizeSelect.addEventListener('change', (e) => {
                if (this.isHTMLMode) return;
                const size = e.target.value;
                if (!size) return;

                this.contentArea.focus();
                document.execCommand('styleWithCSS', false, false);
                document.execCommand('fontSize', false, '7');
                document.execCommand('styleWithCSS', false, true);

                this.contentArea.querySelectorAll('font[size="7"]').forEach(el => {
                    el.removeAttribute('size');
                    el.style.fontSize = size;
                });

                e.target.value = '';
                this.closePopovers();
            });
        }

        const backColorPicker = this.toolbar.querySelector('[data-role="backcolor"]');
        if (backColorPicker) {
            backColorPicker.addEventListener('input', (e) => {
                if (this.isHTMLMode) return;
                this.contentArea.focus();
                document.execCommand('hiliteColor', false, e.target.value);
            });
        }

        const colorPicker = this.toolbar.querySelector('[data-role="forecolor"]');
        if (colorPicker) {
            colorPicker.addEventListener('input', (e) => {
                if (this.isHTMLMode) return;
                this.contentArea.focus();
                document.execCommand('foreColor', false, e.target.value);
            });
        }

        this.contentArea.addEventListener('dragover', (e) => {
            e.preventDefault();
            this.contentArea.classList.add('drag-over');
        });
        this.contentArea.addEventListener('dragleave', () => {
            this.contentArea.classList.remove('drag-over');
        });
        this.contentArea.addEventListener('drop', async (e) => {
            if (e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files.length > 0) {
                e.preventDefault();
                this.contentArea.classList.remove('drag-over');
                for (const file of e.dataTransfer.files) {
                    if (file.type.startsWith('image/')) {
                        await this.uploadImageFile(file);
                    } else if (this.options.fileUploadUrl) {
                        await this.uploadAttachmentFile(file);
                    }
                }
            }
        });

        this.contentArea.addEventListener('keyup', () => this.updateToolbarState(buttons));
        this.contentArea.addEventListener('mouseup', () => this.updateToolbarState(buttons));
        this.contentArea.addEventListener('click', () => {
            this.closePopovers();
            this.updateToolbarState(buttons);
        });
    }

    updateToolbarState(buttons) {
        buttons.forEach(btn => {
            const command = btn.getAttribute('data-command');
            if (['bold', 'italic', 'underline', 'strikeThrough', 'justifyLeft', 'justifyCenter', 'justifyRight'].includes(command)) {
                if (document.queryCommandState(command)) {
                    btn.classList.add('active');
                } else {
                    btn.classList.remove('active');
                }
            }
        });
    }

    getUploadHeaders() {
        const headers = {};
        if (this.options.csrfToken) {
            headers['X-CSRF-Token'] = this.options.csrfToken;
        }
        return headers;
    }

    handleImageUpload() {
        const input = document.createElement('input');
        input.setAttribute('type', 'file');
        input.setAttribute('accept', 'image/*');
        input.click();

        input.onchange = async () => {
            const file = input.files[0];
            if (!file) return;
            await this.uploadImageFile(file);
        };
    }

    async uploadImageFile(file) {
        if (this.options.imageUploadUrl) {
            const formData = new FormData();
            formData.append('file', file);

            try {
                const response = await fetch(this.options.imageUploadUrl, {
                    method: 'POST',
                    headers: this.getUploadHeaders(),
                    body: formData
                });

                const result = await response.json();
                if (result.error) {
                    alert(result.error);
                    return;
                }
                if (result.url) {
                    this.contentArea.focus();
                    document.execCommand('insertImage', false, result.url);
                    return;
                }
            } catch (error) {
                console.error('CEditor Image upload failed:', error);
                alert('이미지 업로드 중 서버 통신 오류가 발생했습니다.');
                return;
            }
        } else if (this.options.fallbackBase64) {
            const reader = new FileReader();
            reader.onload = (ev) => {
                this.contentArea.focus();
                document.execCommand('insertImage', false, ev.target.result);
            };
            reader.readAsDataURL(file);
        } else {
            alert('이미지 업로드 엔드포인트(imageUploadUrl)가 설정되지 않았습니다.');
        }
    }

    handleFileUpload() {
        const input = document.createElement('input');
        input.setAttribute('type', 'file');
        input.click();

        input.onchange = async () => {
            const file = input.files[0];
            if (!file) return;
            await this.uploadAttachmentFile(file);
        };
    }

    async uploadAttachmentFile(file) {
        if (!this.options.fileUploadUrl) {
            alert('파일 업로드 엔드포인트(fileUploadUrl)가 설정되지 않았습니다.');
            return;
        }
        const formData = new FormData();
        formData.append('file', file);

        try {
            const response = await fetch(this.options.fileUploadUrl, {
                method: 'POST',
                headers: this.getUploadHeaders(),
                body: formData
            });

            const result = await response.json();
            if (result.error) {
                alert(result.error);
                return;
            }
            if (result.file_uuid) {
                const sizeText = this.formatBytes(result.size || 0);
                const cardHtml = `
                    <div class="ceditor-file-card" contenteditable="false" data-file-uuid="${this.escapeHtml(result.file_uuid)}">
                        <div class="file-icon"><i class="fas fa-file-arrow-down"></i></div>
                        <div class="file-info">
                            <span class="file-name">${this.escapeHtml(result.name)}</span>
                            <span class="file-size">${sizeText}</span>
                        </div>
                        <a href="${this.escapeHtml(result.download_url)}" class="btn-download" download>다운로드</a>
                    </div><p><br></p>`;
                this.contentArea.focus();
                document.execCommand('insertHTML', false, cardHtml);
            }
        } catch (error) {
            console.error('CEditor File upload failed:', error);
            alert('파일 업로드 중 서버 통신 오류가 발생했습니다.');
        }
    }

    formatBytes(bytes) {
        if (bytes === 0) return '0 B';
        const k = 1024;
        const sizes = ['B', 'KB', 'MB', 'GB'];
        const i = Math.floor(Math.log(bytes) / Math.log(k));
        return parseFloat((bytes / Math.pow(k, i)).toFixed(2)) + ' ' + sizes[i];
    }

    escapeHtml(str) {
        return String(str)
            .replace(/&/g, '&amp;')
            .replace(/</g, '&lt;')
            .replace(/>/g, '&gt;')
            .replace(/"/g, '&quot;')
            .replace(/'/g, '&#39;');
    }

    getHTML() {
        if (this.isHTMLMode) {
            return this.htmlArea.value;
        }
        return this.contentArea.innerHTML;
    }

    setHTML(html) {
        if (this.isHTMLMode) {
            this.htmlArea.value = html;
        } else {
            this.contentArea.innerHTML = html;
        }
    }

    handleTableInsert() {
        const rows = prompt('몇 줄(행) 짜리 표를 만들까요?', '3');
        const cols = prompt('몇 칸(열) 짜리 표를 만들까요?', '3');

        const rowCount = parseInt(rows, 10);
        const colCount = parseInt(cols, 10);

        if (isNaN(rowCount) || isNaN(colCount) || rowCount <= 0 || colCount <= 0 || rowCount > 30 || colCount > 20) {
            alert('1~30행, 1~20열 범위의 올바른 숫자를 입력해 주세요.');
            return;
        }

        let tableHTML = '<table class="ceditor-table"><tbody>';
        for (let r = 0; r < rowCount; r++) {
            tableHTML += '<tr>';
            for (let c = 0; c < colCount; c++) {
                if (r === 0) {
                    tableHTML += '<th>제목</th>';
                } else {
                    tableHTML += '<td>내용</td>';
                }
            }
            tableHTML += '</tr>';
        }
        tableHTML += '</tbody></table><p><br></p>';

        this.contentArea.focus();
        document.execCommand('insertHTML', false, tableHTML);
    }

    handleYoutubeEmbed() {
        const url = prompt('유튜브 영상 URL을 입력하세요:', 'https://www.youtube.com/watch?v=...');
        if (!url) return;

        const match = url.match(/(?:youtu\.be\/|youtube\.com\/(?:embed\/|v\/|watch\?v=|watch\?.+&v=))([a-zA-Z0-9_-]{11})/);

        if (match && match[1]) {
            const videoId = match[1];
            const iframeHTML = `<br><iframe width="560" height="315" src="https://www.youtube.com/embed/${videoId}" frameborder="0" allow="accelerometer; autoplay; clipboard-write; encrypted-media; gyroscope; picture-in-picture" allowfullscreen></iframe><br>`;

            this.contentArea.focus();
            document.execCommand('insertHTML', false, iframeHTML);
        } else {
            alert('유효한 유튜브 URL이 아닙니다.');
        }
    }

    toggleHTMLMode(btn) {
        this.isHTMLMode = !this.isHTMLMode;

        if (this.isHTMLMode) {
            this.htmlArea.value = this.contentArea.innerHTML;
            this.contentArea.style.display = 'none';
            this.htmlArea.style.display = 'block';
            btn.classList.add('active');
        } else {
            this.contentArea.innerHTML = this.htmlArea.value;
            this.htmlArea.style.display = 'none';
            this.contentArea.style.display = 'block';
            btn.classList.remove('active');
        }
    }
}

if (typeof window !== 'undefined') {
    window.CEditor = CEditor;
}
